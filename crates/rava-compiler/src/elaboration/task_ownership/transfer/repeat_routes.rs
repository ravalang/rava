//! Pure record recurrences inspect one old head before publishing a round delta.
use super::*;

pub(super) fn workspace() -> usize {
    size_of::<Option<AdmittedTask<Option<storage::working::RecordRouting<'_>>>>>()
        + size_of::<[ScratchId; 3]>()
        + size_of::<Option<ScratchId>>()
        + size_of::<[State; 2]>()
        + size_of::<Flow>()
        + size_of::<[usize; 4]>()
        + size_of::<Result<Option<Flow>, Diagnostic>>()
        + size_of::<Option<AdmittedTask<storage::working::RoutingHead<'_, '_>>>>()
}

impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    pub(super) fn routed_repeat(
        &mut self,
        expression: &'a Expr,
        depth: usize,
        initial: &Outcome,
    ) -> Result<Option<Flow>, Diagnostic> {
        let at = expression.span;
        self.charge(3, at)?;
        let retained = self.all_live();
        let order = self.worklist.storage_session().record_routing(
            expression,
            depth,
            self.arena.value(initial.value, at)?,
            retained,
            at,
        )?;
        if order.value().is_none() {
            return Ok(None);
        }
        let bytes = order.metadata_bytes();
        self.reserve(bytes, at)?;
        let result = (|| {
            // The caller keeps its complete initial input. The working head
            // owns an independent graph; its field key set remains fixed.
            let external = self.external();
            let head = self.arena.begin_record_routes(
                initial.value,
                order.value().as_ref().expect("eligible routing order"),
                external,
                at,
                &mut self.worklist.storage_session(),
            )?;
            let head_bytes = head.metadata_bytes();
            self.reserve(head_bytes, at)?;
            let mut head = Some(head);
            let solve = (|| {
                loop {
                    let external = self.external();
                    let grew = self.arena.route_record_round(
                        head.as_mut().expect("exclusive routing head"),
                        external,
                        &mut self.worklist.storage_session(),
                    )?;
                    if !grew {
                        break;
                    }
                }
                let external = self.external();
                self.arena.complete_record_routes(
                    &mut head,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )
            })();
            drop(head);
            self.release(head_bytes);
            let value = solve?;
            let state = self.state_copy(&initial.state, at)?;
            let flow = self.flow_one(state, value, at)?;
            Ok(Some(flow))
        })();
        drop(order);
        self.release(bytes);
        result
    }
}

#[cfg(test)]
mod tests;
