//! Exact destinations own independent environment and Cell snapshots.
use super::*;
pub(super) struct State {
    pub(super) environment: ScratchId,
    pub(super) cells: ScratchId,
    pub(super) repeated: bool,
}
pub(super) struct Outcome {
    pub(super) exit: Exit,
    pub(super) value: ScratchId,
    pub(super) state: State,
}
#[derive(Default)]
pub(super) struct Flow {
    pub(super) outcomes: Vec<Outcome>,
}
impl Transfer<'_, '_, '_, '_> {
    pub(super) fn state_copy(&mut self, state: &State, at: Span) -> Result<State, Diagnostic> {
        let environment = self.copy(state.environment, at)?;
        let cells = self.copy(state.cells, at)?;
        Ok(State {
            environment,
            cells,
            repeated: state.repeated,
        })
    }
    pub(super) fn drop_state(&mut self, state: State, at: Span) -> Result<(), Diagnostic> {
        self.remove(state.environment, at)?;
        self.remove(state.cells, at)
    }
    pub(super) fn drop_outcome(&mut self, value: Outcome, at: Span) -> Result<(), Diagnostic> {
        self.remove(value.value, at)?;
        self.drop_state(value.state, at)
    }
    pub(super) fn flow_add(
        &mut self,
        flow: &mut Flow,
        value: Outcome,
        at: Span,
    ) -> Result<(), Diagnostic> {
        for index in 0..flow.outcomes.len() {
            self.charge(1, at)?;
            if flow.outcomes[index].exit == value.exit {
                let old = &flow.outcomes[index];
                let joined_value = self.join(old.value, value.value, at)?;
                self.charge(1, at)?;
                if value.exit == Exit::Return {
                    // Return never resumes lexical evaluation. Keep one valid,
                    // counted environment instead of constructing a dead union.
                    // Values, closure captures and Cell contents own their facts.
                    self.charge(12, at)?;
                    self.arena.environment(old.state.environment, at)?;
                    self.arena.environment(value.state.environment, at)?;
                    let cells = self.join(old.state.cells, value.state.cells, at)?;
                    self.charge(4, at)?;
                    let joined = Outcome {
                        exit: Exit::Return,
                        value: joined_value,
                        state: State {
                            environment: old.state.environment,
                            cells,
                            repeated: old.state.repeated || value.state.repeated,
                        },
                    };
                    let old = std::mem::replace(&mut flow.outcomes[index], joined);
                    // The replacement owns old.environment. Removing the whole
                    // old outcome here would invalidate that live owner.
                    self.remove(old.value, at)?;
                    self.remove(old.state.cells, at)?;
                    self.drop_outcome(value, at)?;
                    return Ok(());
                }
                let environment = self.join(old.state.environment, value.state.environment, at)?;
                let cells = self.join(old.state.cells, value.state.cells, at)?;
                let joined = Outcome {
                    exit: value.exit,
                    value: joined_value,
                    state: State {
                        environment,
                        cells,
                        repeated: old.state.repeated || value.state.repeated,
                    },
                };
                let old = std::mem::replace(&mut flow.outcomes[index], joined);
                self.drop_outcome(old, at)?;
                self.drop_outcome(value, at)?;
                return Ok(());
            }
        }
        self.grow(&mut flow.outcomes, at)?;
        self.charge(2, at)?;
        flow.outcomes.push(value);
        Ok(())
    }
    pub(super) fn flow_merge(
        &mut self,
        target: &mut Flow,
        mut source: Flow,
        at: Span,
    ) -> Result<(), Diagnostic> {
        for value in source.outcomes.drain(..) {
            self.flow_add(target, value, at)?;
        }
        self.drop_vector(source.outcomes);
        Ok(())
    }
    pub(super) fn flow_local(
        &mut self,
        flow: &mut Flow,
        at: Span,
    ) -> Result<Option<Outcome>, Diagnostic> {
        for index in 0..flow.outcomes.len() {
            self.charge(1, at)?;
            if flow.outcomes[index].exit == Exit::Local {
                self.charge(
                    (flow.outcomes.len() - index - 1)
                        .saturating_mul(size_of::<Outcome>().div_ceil(size_of::<usize>())),
                    at,
                )?;
                return Ok(Some(flow.outcomes.remove(index)));
            }
        }
        Ok(None)
    }
    pub(super) fn flow_one(
        &mut self,
        state: State,
        value: ScratchId,
        at: Span,
    ) -> Result<Flow, Diagnostic> {
        let mut flow = Flow::default();
        self.flow_add(
            &mut flow,
            Outcome {
                exit: Exit::Local,
                value,
                state,
            },
            at,
        )?;
        Ok(flow)
    }
    pub(super) fn same(
        &mut self,
        left: ScratchId,
        right: ScratchId,
        kind: u8,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.charge(6, at)?;
        let retained = self.all_live();
        let mut session = self.worklist.storage_session();
        let answer = match kind {
            0 => session.equal_value(
                self.arena.value(left, at)?,
                self.arena.value(right, at)?,
                retained,
                at,
            )?,
            1 => session.equal_environment(
                self.arena.environment(left, at)?,
                self.arena.environment(right, at)?,
                retained,
                at,
            )?,
            2 => session.equal_store(
                self.arena.store(left, at)?,
                self.arena.store(right, at)?,
                retained,
                at,
            )?,
            _ => return Err(failure("Comparison needs its retained owner kind.", at)),
        };
        Ok(*answer.value())
    }
}

#[cfg(test)]
mod tests;
