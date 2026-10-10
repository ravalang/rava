//! Borrow a checked function together with the semantic row that owns its ordinals.
use super::*;
use crate::elaboration::checked_rows::index::CheckedFunctionRef;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct FunctionKey {
    pub(super) row: usize,
    ordinal: usize,
}

#[derive(Clone, Copy)]
pub(super) struct TaskFunction<'a, 'm> {
    pub(super) view: CheckedRowView<'a, 'm>,
    ordinal: usize,
}

impl<'a, 'm> TaskFunction<'a, 'm> {
    pub(super) fn new(
        view: CheckedRowView<'a, 'm>,
        ordinal: usize,
        at: Span,
    ) -> Result<Self, Diagnostic> {
        if view
            .checker()
            .functions
            .get(ordinal)
            .is_none_or(Option::is_none)
        {
            return Err(interface_concepts::reference_failure(
                "task function",
                "The task function needs its checked body in the originating source row.",
                at,
            ));
        }
        Ok(Self { view, ordinal })
    }

    pub(super) fn retained(function: CheckedFunctionRef<'a>) -> Self {
        Self {
            view: function.view(),
            ordinal: function.ordinal(),
        }
    }

    pub(super) fn body(self) -> &'a Function {
        self.view.checker().functions[self.ordinal]
            .as_ref()
            .expect("validated task function")
    }

    pub(super) fn key(self) -> FunctionKey {
        FunctionKey {
            // Internal membership only. Diagnostic order follows source traversal.
            row: std::ptr::from_ref(self.view.checker()) as usize,
            ordinal: self.ordinal,
        }
    }
}

impl PartialEq for TaskFunction<'_, '_> {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}
impl Eq for TaskFunction<'_, '_> {}
