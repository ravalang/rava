//! Live metadata admission shared by attachment parsing and export assembly.
use rava_source::{Diagnostic, Span};
use serde::Serialize;
use std::mem::size_of;
mod owned;
pub(super) use owned::{json_heap_storage, workspace_bytes as owned_workspace_bytes};

/// Retained metadata shared by an editor's live analyses: the compiler's
/// package allowance.
pub(super) const MAXIMUM: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

pub(super) struct Memory {
    used: usize,
    maximum: usize,
    peak: usize,
    at: Option<Span>,
}
impl Memory {
    #[cfg(test)]
    pub(super) fn new(retained: usize, at: Span) -> Result<Self, Diagnostic> {
        Self::new_optional(retained, Some(at))
    }
    pub(super) fn new_optional(retained: usize, at: Option<Span>) -> Result<Self, Diagnostic> {
        let mut value = Self {
            used: 0,
            maximum: MAXIMUM,
            peak: 0,
            at,
        };
        value.reserve(retained)?;
        Ok(value)
    }
    pub(super) fn legacy(at: Span) -> Self {
        Self::legacy_optional(Some(at))
    }
    pub(super) fn legacy_optional(at: Option<Span>) -> Self {
        Self {
            used: 0,
            maximum: usize::MAX,
            peak: 0,
            at,
        }
    }
    pub(super) fn used(&self) -> usize {
        self.used
    }
    pub(super) fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    #[cfg(test)]
    pub(super) fn peak(&self) -> usize {
        self.peak
    }
    pub(super) fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        let next = self
            .used
            .checked_add(bytes)
            .ok_or_else(|| self.failure(usize::MAX))?;
        if next > self.maximum {
            return Err(self.failure(next));
        }
        self.used = next;
        self.peak = self.peak.max(next);
        Ok(())
    }
    pub(super) fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted metadata lifetime");
    }
    pub(super) fn exceeded(&self) -> Diagnostic {
        self.failure(self.maximum.saturating_add(1))
    }
    fn failure(&self, observed: usize) -> Diagnostic {
        use rava_source::diagnostic::{Explanation, FactValue, Reason};
        let mut explanation = Explanation::new(Reason::MetadataLimit);
        explanation.fact(
            FactValue::Source {
                name: "retained metadata".into(),
                byte_offset: self.at.map(|at| at.range().start),
                byte_length: self.at.map(|at| at.range().len()),
            },
            self.at,
        );
        explanation.fact(
            FactValue::Budget {
                name: "retained metadata bytes".into(),
                maximum: Some(self.maximum as u64),
                observed: Some(observed as u64),
            },
            self.at,
        );
        self.at
            .map_or_else(
                || {
                    Diagnostic::error(
                        "E_LIMIT",
                        "The retained metadata exceeds its shared allowance.",
                    )
                },
                |at| {
                    Diagnostic::at(
                        "E_LIMIT",
                        "R068",
                        "The retained metadata exceeds its shared allowance.",
                        at,
                    )
                },
            )
            .explained(explanation)
    }
    pub(super) fn bounded(&self) -> bool {
        self.maximum == MAXIMUM
    }
    pub(super) fn replace_since(
        &mut self,
        start: usize,
        retained: usize,
    ) -> Result<(), Diagnostic> {
        debug_assert!(start <= self.used);
        self.used = start;
        self.reserve(retained)
    }
    pub(super) fn projection<T: Serialize + ?Sized>(&self, value: &T) -> Result<usize, Diagnostic> {
        rava_compiler::metadata::projected_json_storage(value, self.remaining())
            .map_err(|observed| self.failure(self.used.saturating_add(observed)))
    }
    pub(super) fn decoded(&mut self, bytes: &[u8]) -> Result<serde_json::Value, Diagnostic> {
        // Both the measuring deserializer and the value deserializer may use
        // an escaped-string buffer, sequentially under this scratch admission.
        let scratch = bytes.len().saturating_mul(2).max(8);
        self.reserve(scratch)?;
        let storage =
            rava_compiler::metadata::canonical_inputs_decoded_storage(bytes, self.remaining())
                .map_err(|observed| self.failure(self.used.saturating_add(observed)))?;
        self.reserve(storage)?;
        let value = serde_json::from_slice(bytes)
            .map_err(|_| self.failure(self.maximum.saturating_add(1)))?;
        self.release(scratch);
        Ok(value)
    }
    pub(super) fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        let bytes = count
            .checked_mul(size_of::<T>())
            .ok_or_else(|| self.failure(usize::MAX))?;
        self.reserve(bytes)?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| self.failure(self.maximum.saturating_add(1)))?;
        self.reserve(
            result
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(result)
    }
    pub(super) fn push<T>(&mut self, values: &mut Vec<T>, value: T) -> Result<(), Diagnostic> {
        if values.len() == values.capacity() {
            let count = values.capacity().saturating_mul(2).max(4);
            let mut next = self.vector(count)?;
            next.append(values);
            let previous = values.capacity().saturating_mul(size_of::<T>());
            *values = next;
            self.release(previous);
        }
        values.push(value);
        Ok(())
    }
    pub(super) fn text(&mut self, value: &str) -> Result<String, Diagnostic> {
        let mut text = self.string(value.len())?;
        text.push_str(value);
        Ok(text)
    }
    pub(super) fn string(&mut self, length: usize) -> Result<String, Diagnostic> {
        self.reserve(length)?;
        let mut text = String::new();
        text.try_reserve_exact(length)
            .map_err(|_| self.failure(self.maximum.saturating_add(1)))?;
        self.reserve(text.capacity().saturating_sub(length))?;
        Ok(text)
    }
    /// An occupied B-tree node has at least five entries except its root.
    /// The bound includes all eleven entry slots and twelve child edges.
    pub(super) fn map_storage<K, V>(count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let node = 16 * size_of::<usize>() + 11 * (size_of::<K>() + size_of::<V>());
        (1 + (count - 1) / 5).saturating_mul(node)
    }
    pub(super) fn map_entry<K, V>(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.reserve(
            Self::map_storage::<K, V>(count.saturating_add(1))
                .saturating_sub(Self::map_storage::<K, V>(count)),
        )
    }
    pub(super) fn copy<T: rava_compiler::metadata::TypedMetadata>(
        &mut self,
        value: &T,
    ) -> Result<T, Diagnostic> {
        let cell = std::cell::RefCell::new(self);
        rava_compiler::metadata::copy_typed_metadata(
            value,
            &mut |bytes| cell.borrow_mut().reserve(bytes),
            &mut |bytes| cell.borrow_mut().release(bytes),
            &|| cell.borrow().exceeded(),
        )
    }
    pub(super) fn typed_storage<T: rava_compiler::metadata::TypedMetadata>(
        &mut self,
        value: &T,
    ) -> Result<usize, Diagnostic> {
        let workspace = rava_compiler::metadata::typed_metadata_workspace_bytes();
        self.reserve(workspace)?;
        let result = rava_compiler::metadata::typed_metadata_heap_storage(value, usize::MAX)
            .map_err(|_| self.exceeded());
        self.release(workspace);
        result
    }
    pub(super) fn finished_storage<T>(
        &mut self,
        visit: impl FnOnce() -> Result<T, usize>,
    ) -> Result<T, Diagnostic> {
        let workspace = owned_workspace_bytes();
        self.reserve(workspace)?;
        let result = visit().map_err(|_| self.exceeded());
        self.release(workspace);
        result
    }
    pub(super) fn value<T: Serialize + ?Sized>(
        &mut self,
        value: &T,
    ) -> Result<serde_json::Value, Diagnostic> {
        let bytes = rava_compiler::metadata::projected_json_storage(value, self.remaining())
            .map_err(|observed| self.failure(self.used.saturating_add(observed)))?;
        self.reserve(bytes)?;
        serde_json::to_value(value).map_err(|_| self.failure(self.maximum.saturating_add(1)))
    }
}
