//! Capture diagnostics and metadata reservation over the shared transport scanner.
use super::*;
use rava_source::json_input as json;

impl json::DocumentBudget for Budget {
    fn remaining(&self) -> usize {
        MAX_METADATA - self.used
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), json::InputError> {
        self.add(bytes)
            .map_err(|_| json::InputError("The captured input metadata exceeds 64 MiB."))
    }
}
fn error(value: json::InputError) -> Diagnostic {
    invalid(value.0)
}
pub(super) struct Document<'a>(json::Document<'a>);
#[derive(Clone, Copy)]
pub(super) struct Value<'a>(json::Value<'a>);
pub(super) struct Values<'a>(json::Values<'a>);
impl<'a> Document<'a> {
    pub(super) fn parse(bytes: &'a [u8], budget: &mut Budget) -> Result<Self, Diagnostic> {
        json::Document::parse(bytes, MAX_ENCODED, budget)
            .map(Self)
            .map_err(error)
    }
    pub(super) fn root(&self) -> Value<'_> {
        Value(self.0.root())
    }
}
impl<'a> Value<'a> {
    pub(super) fn is_null(self) -> bool {
        self.0.is_null()
    }
    pub(super) fn number(self) -> Result<u64, Diagnostic> {
        self.0.number().map_err(error)
    }
    pub(super) fn text_len(self) -> Result<usize, Diagnostic> {
        self.0.text_len().map_err(error)
    }
    pub(super) fn matches(self, expected: &str) -> Result<bool, Diagnostic> {
        self.0.matches(expected).map_err(error)
    }
    pub(super) fn text(
        self,
        maximum: usize,
        budget: Option<&mut Budget>,
    ) -> Result<String, Diagnostic> {
        self.0
            .text(maximum, budget.map(|b| b as &mut dyn json::DocumentBudget))
            .map_err(error)
    }
    pub(super) fn fields(self, expected: &[&str]) -> Result<(), Diagnostic> {
        self.0.fields(expected).map_err(error)
    }
    pub(super) fn field(self, name: &str) -> Result<Self, Diagnostic> {
        self.0.field(name).map(Self).map_err(error)
    }
    pub(super) fn array(self, maximum: usize) -> Result<Values<'a>, Diagnostic> {
        self.0.array(maximum).map(Values).map_err(error)
    }
}
impl Values<'_> {
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}
impl<'a> Iterator for Values<'a> {
    type Item = Value<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(Value)
    }
}
#[cfg(test)]
pub(super) fn version(bytes: &[u8], maximum: usize) -> Result<u32, Diagnostic> {
    json::version(bytes, maximum).map_err(error)
}
