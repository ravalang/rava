//! Shared call roles partition invocations; entries retain exact body authority.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::elaboration::task_ownership) struct InvocationId(
    pub(in crate::elaboration::task_ownership) usize,
);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::elaboration::task_ownership) struct TransferKey {
    pub(in crate::elaboration::task_ownership) function: FunctionKey,
    pub(in crate::elaboration::task_ownership) invocation: InvocationId,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ContextKey {
    Root(FunctionKey),
    Call {
        parent: InvocationId,
        role: usize,
        partition: CallPartition,
    },
}
impl ContextKey {
    pub(super) fn parent(self) -> Option<InvocationId> {
        match self {
            Self::Root(_) => None,
            Self::Call { parent, .. } => Some(parent),
        }
    }
}

pub(super) struct ContextChoice {
    pub(super) key: ContextKey,
    pub(super) invocation: InvocationId,
    pub(super) fresh: bool,
    pub(super) folded: bool,
}

impl TaskWorklist<'_, '_> {
    pub(super) fn choose_context(
        &self,
        function: FunctionKey,
        caller: Option<CallSite>,
        tx: &mut Transaction,
    ) -> Result<ContextChoice, Diagnostic> {
        let key = if let Some(caller) = caller {
            // A shared invocation has several possible body entries. Search the
            // exact requested owner at each ancestor, rather than assigning the
            // invocation one selected row owner.
            tx.lookup(self.owners.len())?;
            if self.owners.contains_key(&function) {
                let mut ancestor = Some(caller.key.invocation);
                while let Some(invocation) = ancestor {
                    tx.tick(1)?;
                    tx.lookup(self.index.len())?;
                    if self.index.contains_key(&TransferKey {
                        function,
                        invocation,
                    }) {
                        return Ok(ContextChoice {
                            key: self.contexts[invocation.0],
                            invocation,
                            fresh: false,
                            folded: true,
                        });
                    }
                    ancestor = self.contexts[invocation.0].parent();
                }
            }
            ContextKey::Call {
                parent: caller.key.invocation,
                role: caller.role.ordinal,
                partition: caller.partition,
            }
        } else {
            ContextKey::Root(function)
        };
        tx.lookup(self.context_index.len())?;
        let known = self.context_index.get(&key).copied();
        if known.is_none() && self.contexts.len() >= MAX_MATERIALIZED_TYPE_NODES {
            return Err(type_diagnostics::limit(
                "task invocation nodes",
                MAX_MATERIALIZED_TYPE_NODES,
                self.contexts.len().saturating_add(1),
                "R058",
                tx.at,
            ));
        }
        Ok(ContextChoice {
            key,
            invocation: known.unwrap_or(InvocationId(self.contexts.len())),
            fresh: known.is_none(),
            folded: false,
        })
    }

    pub(super) fn repeated_descendants(
        &self,
        target: usize,
        choice: &ContextChoice,
        caller: Option<CallSite>,
        tx: &mut Transaction,
    ) -> Result<Vec<usize>, Diagnostic> {
        let count = self.entries.len() + usize::from(target == self.entries.len());
        let mut reached = tx.indices(count)?;
        let mut marked = tx.marks(count)?;
        reached.push(target);
        marked[target] = 1;
        if choice.folded {
            // Folding through a shared ancestor also covers alternative entries
            // on that context path. Their reached off-cycle helpers must receive
            // multiplicity before a later strong-write conclusion.
            let mut path = tx.marks(self.contexts.len())?;
            let mut ancestor = Some(caller.expect("recursive caller").key.invocation);
            while let Some(invocation) = ancestor {
                tx.tick(1)?;
                path[invocation.0] = 1;
                if invocation == choice.invocation {
                    break;
                }
                ancestor = self.contexts[invocation.0].parent();
            }
            for (index, entry) in self.entries.iter().enumerate() {
                tx.tick(1)?;
                if path[entry.key.invocation.0] != 0 && marked[index] == 0 {
                    marked[index] = 1;
                    reached.push(index);
                }
            }
            let bytes = path.capacity();
            drop(path);
            tx.release(bytes);
        }
        let mut position = 0;
        while position < reached.len() {
            tx.tick(1)?;
            if let Some(entry) = self.entries.get(reached[position]) {
                for key in &entry.callees {
                    tx.lookup(self.index.len())?;
                    let index = *self.index.get(key).ok_or_else(|| failure(tx.at))?;
                    if marked[index] == 0 {
                        marked[index] = 1;
                        reached.push(index);
                    }
                }
            }
            position += 1;
        }
        let bytes = marked.capacity();
        drop(marked);
        tx.release(bytes);
        Ok(reached)
    }
}
