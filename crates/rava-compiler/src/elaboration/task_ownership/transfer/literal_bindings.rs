//! Closed primitive literals need no materialized ownership fact.
use super::*;

pub(super) struct LiteralRun<'a> {
    body: &'a [Statement],
    start: usize,
    end: usize,
}

type LiteralRunKey = (usize, usize, usize);

impl LiteralRun<'_> {
    fn key(&self) -> LiteralRunKey {
        (self.body.as_ptr().addr(), self.body.len(), self.start)
    }
}

struct LiteralRunPosition {
    index: usize,
    end: Option<usize>,
}

pub(super) fn workspace() -> usize {
    type Workspace<'a, 'm> = (
        &'a Statement,
        &'a [Statement],
        Option<&'a Statement>,
        Option<&'a State>,
        &'a Binding,
        &'a Expr,
        [&'a Ty; 2],
        &'a Environment<'a, 'm>,
        Option<&'a Value<'a, 'm>>,
        ScratchId,
        [Span; 2],
        [usize; 12],
        [Option<usize>; 2],
        &'a mut Option<usize>,
        [bool; 4],
        &'a mut bool,
        Result<bool, Diagnostic>,
        Result<usize, Diagnostic>,
        LiteralRun<'a>,
        [Vec<LiteralRun<'a>>; 2],
        &'a LiteralRun<'a>,
        [LiteralRunKey; 2],
        std::cmp::Ordering,
        [LiteralRunPosition; 2],
        Result<LiteralRunPosition, Diagnostic>,
        Result<(), Diagnostic>,
    );
    size_of::<Workspace<'_, '_>>()
}

fn primitive(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Number | Ty::String | Ty::Bool | Ty::Unit)
}

impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    pub(super) fn literal_bindings(
        &mut self,
        environment: ScratchId,
        body: &'a [Statement],
        mut index: usize,
        depth: usize,
    ) -> Result<usize, Diagnostic> {
        let Some(first) = body.get(index) else {
            return Ok(index);
        };
        let start = index;
        let at = Node::Statement(first).span();
        let position = self.literal_run(body, start, at)?;
        let end = position.end;
        let mut count = None;
        let mut depth_proved = false;
        if let Some(end) = end {
            while index < end {
                let statement = &body[index];
                if !self.literal_binding_in_run::<true>(
                    environment,
                    statement,
                    depth,
                    &mut count,
                    &mut depth_proved,
                )? {
                    return Ok(index);
                }
                self.charge(1, Node::Statement(statement).span())?;
                index += 1;
            }
        }
        // A prior run may have stopped on an owned binding. Its positive end
        // says nothing about the next statement's immutable eligibility.
        while let Some(statement) = body.get(index) {
            if !self.literal_binding_in_run::<false>(
                environment,
                statement,
                depth,
                &mut count,
                &mut depth_proved,
            )? {
                break;
            }
            self.charge(1, Node::Statement(statement).span())?;
            index += 1;
        }
        if end.is_none() && index > start {
            self.retain_literal_run(body, start, index, position.index, at)?;
        }
        Ok(index)
    }

    fn literal_run(
        &mut self,
        body: &'a [Statement],
        start: usize,
        at: Span,
    ) -> Result<LiteralRunPosition, Diagnostic> {
        self.charge(6, at)?;
        let key = (body.as_ptr().addr(), body.len(), start);
        let mut lower = 0;
        let mut upper = self.literal_runs.len();
        while lower < upper {
            // The bound update, midpoint, exact three-part comparison and
            // borrowed entry inspection are admitted before each probe.
            self.charge(12, at)?;
            let middle = lower + (upper - lower) / 2;
            let run = &self.literal_runs[middle];
            match key.cmp(&run.key()) {
                std::cmp::Ordering::Less => upper = middle,
                std::cmp::Ordering::Greater => lower = middle + 1,
                std::cmp::Ordering::Equal => {
                    let end = run.end;
                    self.charge(2, at)?;
                    return Ok(LiteralRunPosition {
                        index: middle,
                        end: Some(end),
                    });
                }
            }
        }
        self.charge(2, at)?;
        Ok(LiteralRunPosition {
            index: lower,
            end: None,
        })
    }

    fn retain_literal_run(
        &mut self,
        body: &'a [Statement],
        start: usize,
        end: usize,
        position: usize,
        at: Span,
    ) -> Result<(), Diagnostic> {
        self.charge(2, at)?;
        if self.literal_runs.len() >= MAX_MATERIALIZED_TYPE_NODES {
            return Ok(());
        }
        // Admission covers the complete suffix movement and new entry before
        // growth, so publication has no fallible step after capacity changes.
        self.charge(
            (self.literal_runs.len() - position)
                .saturating_mul(size_of::<LiteralRun<'_>>().div_ceil(size_of::<usize>()))
                .saturating_add(6),
            at,
        )?;
        let candidate = LiteralRun { body, start, end };
        let mut runs = std::mem::take(&mut self.literal_runs);
        let grown = self.grow(&mut runs, at);
        self.literal_runs = runs;
        grown?;
        self.literal_runs.insert(position, candidate);
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn literal_binding(
        &mut self,
        environment: ScratchId,
        statement: &Statement,
        depth: usize,
    ) -> Result<bool, Diagnostic> {
        self.literal_binding_in_run::<false>(environment, statement, depth, &mut None, &mut false)
    }

    fn literal_binding_in_run<const PROVED: bool>(
        &mut self,
        environment: ScratchId,
        statement: &Statement,
        depth: usize,
        count: &mut Option<usize>,
        depth_proved: &mut bool,
    ) -> Result<bool, Diagnostic> {
        let at = Node::Statement(statement).span();
        self.charge(1, at)?;
        let Statement::Let(binding, expression) = statement else {
            return Ok(false);
        };
        if !PROVED {
            self.charge(3, at)?;
            if !matches!(expression.kind, Kind::Literal(_))
                || !primitive(&binding.ty)
                || !primitive(&expression.ty)
            {
                return Ok(false);
            }
        }
        if *depth_proved {
            // Every eligible literal in this invocation has the same two
            // depths. Keep each authored visit after the first guards pass.
            self.charge(1, at)?;
            self.charge(1, expression.span)?;
        } else {
            self.charge(2, at)?;
            if depth > 512 {
                return Err(type_diagnostics::limit(
                    "task checked IR levels",
                    512,
                    depth,
                    "R058",
                    at,
                ));
            }
            self.charge(2, expression.span)?;
            if depth + 1 > 512 {
                return Err(type_diagnostics::limit(
                    "task checked IR levels",
                    512,
                    depth + 1,
                    "R058",
                    expression.span,
                ));
            }
            *depth_proved = true;
        }
        self.charge(1, at)?;
        let count = match *count {
            Some(count) => count,
            None => {
                self.charge(4, at)?;
                let length = self.arena.environment(environment, at)?.len();
                *count = Some(length);
                length
            }
        };
        if count == 0 {
            return Ok(true);
        }
        self.charge(
            12 + crate::package::interface::admission::btree_comparisons(count),
            at,
        )?;
        // Inspect each scalar/container empty flag only after its charge. The
        // separately retained entry and its original receipt stay unchanged.
        Ok(self
            .arena
            .environment(environment, at)?
            .get(&binding.id)
            .is_none_or(Value::empty))
    }
}

#[cfg(test)]
mod tests;
