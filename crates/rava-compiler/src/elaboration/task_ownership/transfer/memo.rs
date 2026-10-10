//! Complete deterministic queries retain their checked occurrence and input.
use super::*;
mod template;

pub(super) fn qualification_workspace() -> usize {
    size_of::<(
        TaskFunction<'_, '_>,
        &Signature,
        &GenericFacts<'_, '_>,
        &Value<'_, '_>,
        FormalGeneric<'_, '_>,
        Option<&FormalKey>,
        std::collections::btree_set::Iter<'_, FormalKey>,
        [usize; 5],
        [bool; 3],
        Result<bool, Diagnostic>,
    )>()
}
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    pub(super) fn typed(&mut self, ty: &'a Ty, at: Span) -> Result<ScratchId, Diagnostic> {
        self.type_query(ty, QueryKind::Type, at)
    }
    pub(super) fn task_result(&mut self, ty: &'a Ty, at: Span) -> Result<ScratchId, Diagnostic> {
        self.type_query(ty, QueryKind::TaskResult, at)
    }
    fn type_query(
        &mut self,
        ty: &'a Ty,
        kind: QueryKind,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let function = self
            .function
            .ok_or_else(|| failure("Type queries need the current checked body.", at))?;
        let generic = self
            .generic
            .ok_or_else(|| failure("Type queries need their current ordered facts.", at))?;
        self.type_query_for(function, generic, ty, kind, at)
    }
    pub(super) fn typed_for(
        &mut self,
        function: TaskFunction<'a, 'm>,
        generic: ScratchId,
        ty: &'a Ty,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        self.type_query_for(function, generic, ty, QueryKind::Type, at)
    }
    fn type_query_for(
        &mut self,
        function: TaskFunction<'a, 'm>,
        generic: ScratchId,
        ty: &'a Ty,
        kind: QueryKind,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let mut template = None;
        for index in 0..self.memo.len() {
            self.charge(6, at)?;
            let entry = &self.memo[index];
            if entry.function != function || !std::ptr::eq(entry.ty, ty) || entry.kind != kind {
                continue;
            }
            let facts = entry.facts;
            let value = entry.value;
            let retained = self.all_live();
            let equal = self.worklist.storage_session().equal_generic_facts(
                self.arena.generics(generic, at)?,
                self.arena.generics(facts, at)?,
                retained,
                at,
            )?;
            if *equal.value() {
                return self.copy(value, at);
            }
            if entry.template {
                template = Some(value);
            }
        }
        self.charge(3, at)?;
        if self.memo.len() >= MAX_MATERIALIZED_TYPE_NODES {
            return Err(type_diagnostics::limit(
                "task type memo entries",
                MAX_MATERIALIZED_TYPE_NODES,
                self.memo.len() + 1,
                "R058",
                at,
            ));
        }
        let retained = self.all_live();
        let result = if let Some(template) = template {
            template::instantiate(
                function,
                self.arena.value(template, at)?,
                self.arena.generics(generic, at)?,
                retained,
                at,
                &mut self.worklist.storage_session(),
            )?
        } else {
            self.prepare_empty_types(at)?;
            let retained = self.all_live();
            let query = match kind {
                QueryKind::Type => types::type_value_cached,
                QueryKind::TaskResult => types::task_result_value_cached,
            };
            query(
                function,
                self.arena.generics(generic, at)?,
                ty,
                retained,
                at,
                &mut self.worklist.storage_session(),
                &mut self.empty_types,
            )?
        };
        let value = self.adopt_value(result, at)?;
        let template = self.declaration_facts(function, generic, at)?;
        let facts = self.copy(generic, at)?;
        // Prepare the caller's independent returned owner while old/new complete
        // input/output versions remain retained. Publication below cannot fail.
        let output = self.copy(value, at)?;
        self.retain_type(
            TypeMemo {
                function,
                ty,
                kind,
                facts,
                value,
                template,
            },
            at,
        )?;
        Ok(output)
    }
    fn declaration_facts(
        &mut self,
        function: TaskFunction<'a, 'm>,
        generic: ScratchId,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.charge(6, at)?;
        let signature = &function.body().signature;
        let count = signature.rigids.len();
        if count == 0
            || count != signature.generic_names.len()
            || self.arena.generics(generic, at)?.len() != count
        {
            return Ok(false);
        }
        for ordinal in 0..count {
            // Qualify only an exact, single declaration atom at each root.
            // All inventories and pointer/ordinal comparisons are admitted
            // before the complete borrowed input is inspected.
            self.charge(24, at)?;
            let value = &self.arena.generics(generic, at)?[ordinal];
            if value.local
                || !value.cells.is_empty()
                || !value.fields.is_empty()
                || !value.items.is_empty()
                || !value.closures.is_empty()
                || value.formals.encounter.len() != 1
                || value.formals.membership.len() != 1
            {
                return Ok(false);
            }
            let atom = value.formals.encounter[0];
            if atom.function != function
                || atom.ordinal != ordinal
                || atom.rigid != signature.rigids[ordinal]
                || value.formals.membership.iter().next() != Some(&atom.key())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn retain_type(&mut self, entry: TypeMemo<'a, 'm>, at: Span) -> Result<(), Diagnostic> {
        let mut memo = std::mem::take(&mut self.memo);
        let admitted = (|| {
            self.grow(&mut memo, at)?;
            self.charge(6, at)
        })();
        // A late refusal keeps every previously published member. Its admitted
        // replacement capacity, if any, also remains live in the same ledger.
        self.memo = memo;
        admitted?;
        self.memo.push(entry);
        Ok(())
    }
}
#[cfg(test)]
mod tests;
