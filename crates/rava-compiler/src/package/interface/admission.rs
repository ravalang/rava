//! Logical output storage is admitted before JSON projection or owned copies.
use rava_source::{Diagnostic, Span};
use serde::Serialize;
use serde_json::{Value, ser::Formatter};
use std::{
    cell::Cell,
    io::{self, Write},
    mem::size_of,
    sync::Arc,
};

/// The live metadata one package may hold, the caller's retained baseline
/// included.
pub(crate) const MAXIMUM: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
// A root B-tree node plus a conservative per-entry share of internal nodes.
// This covers std's eleven-entry nodes, including the sparsest legal occupancy.
const OBJECT_ROOT: usize = 768;
const OBJECT_ENTRY: usize = 192;

/// Pinned Rust 1.96 uses B=6 and at most eleven key comparisons per node.
/// A nonempty tree with h edges needs at least 2*6^h-1 entries: a non-leaf
/// root has two children and each later non-root node has five keys/six edges.
/// A search visits distinct occupied entries, so the entry count also bounds
/// comparisons. This is tighter for the small maps used by structural facts.
pub(crate) fn btree_comparisons(count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let mut nodes = 1usize;
    let mut minimum = 11usize;
    while count >= minimum {
        nodes += 1;
        let Some(next) = minimum
            .checked_mul(6)
            .and_then(|value| value.checked_add(5))
        else {
            break;
        };
        minimum = next;
    }
    count.min(11 * nodes)
}

pub(crate) struct Budget {
    used: usize,
    maximum: usize,
    peak: usize,
    span: Span,
    package_resource: Option<&'static str>,
    presentation: Option<Arc<crate::elaboration::presentation::NamePresentation>>,
    presentation_bytes: usize,
    mirrored_bytes: usize,
}
impl Budget {
    pub(crate) fn new(maximum: usize, span: Span) -> Self {
        Self {
            used: 0,
            maximum: maximum.min(MAXIMUM),
            peak: 0,
            span,
            package_resource: None,
            presentation: None,
            presentation_bytes: 0,
            mirrored_bytes: 0,
        }
    }
    pub(crate) fn package(maximum: usize, span: Span, resource: &'static str) -> Self {
        let mut budget = Self::new(maximum, span);
        budget.package_resource = Some(resource);
        budget
    }
    pub(crate) fn used(&self) -> usize {
        self.used
    }
    pub(crate) fn span(&self) -> Span {
        self.span
    }
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }
    pub(crate) fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    pub(crate) fn attach_presentation(
        &mut self,
        presentation: &Arc<crate::elaboration::presentation::NamePresentation>,
    ) {
        assert!(self.presentation.is_none());
        self.presentation_bytes = presentation.metadata_bytes();
        self.presentation = Some(Arc::clone(presentation));
    }
    pub(crate) fn synchronize_presentation(&mut self) -> Result<(), Diagnostic> {
        if let Some(presentation) = &self.presentation {
            let retained = presentation.metadata_bytes();
            let observed = self
                .used
                .saturating_sub(self.presentation_bytes)
                .saturating_add(retained);
            if observed > self.maximum {
                return Err(self.failure(observed));
            }
            self.used = observed;
            self.peak = self.peak.max(observed);
            self.presentation_bytes = retained;
        }
        Ok(())
    }
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        self.synchronize_presentation()?;
        let observed = self.used.saturating_add(bytes);
        if observed > self.maximum {
            return Err(self.failure(observed));
        }
        if let Some(presentation) = &self.presentation {
            presentation.reserve_external(bytes, self.span)?;
            self.mirrored_bytes += bytes;
        }
        self.used = observed;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    pub(crate) fn release(&mut self, bytes: usize) {
        if let Some(presentation) = &self.presentation {
            self.mirrored_bytes = self
                .mirrored_bytes
                .checked_sub(bytes)
                .expect("admitted interface output");
            presentation.release_external(bytes);
        }
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted interface storage");
    }
    pub(crate) fn failure(&self, observed: usize) -> Diagnostic {
        if let Some(resource) = self.package_resource {
            return crate::package::diagnostics::limit(
                resource,
                self.maximum as u64,
                observed as u64,
                Some(self.span),
            );
        }
        crate::elaboration::interface_concepts::limit(
            "resolved interface metadata bytes",
            self.maximum,
            observed,
            self.span,
        )
    }
    pub(crate) fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        self.reserve(count.saturating_mul(size_of::<T>()))?;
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
    pub(crate) fn measure<T: Serialize + ?Sized>(&self, value: &T) -> Result<Measure, Diagnostic> {
        measure(value, self.remaining())
            .map_err(|observed| self.failure(self.used.saturating_add(observed)))
    }
    pub(crate) fn value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<Value, Diagnostic> {
        let measured = self.measure(value)?;
        self.reserve(measured.storage)?;
        serde_json::to_value(value).map_err(|_| {
            crate::elaboration::interface_concepts::reference_failure(
                "checked interface",
                "The interface projection must satisfy its JSON contract.",
                self.span,
            )
        })
    }
    pub(crate) fn key<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<Vec<u8>, Diagnostic> {
        let before = self.used;
        let measured = self.measure(value)?;
        // The JSON tree and sorting scratch coexist with old/new geometric
        // output buffers during growth.
        self.reserve(
            measured
                .storage
                .saturating_mul(2)
                .saturating_add(measured.canonical.saturating_mul(3).max(8)),
        )?;
        let value = serde_json::to_value(value)
            .map_err(|_| self.failure(self.maximum.saturating_add(1)))?;
        let key = crate::metadata::canonical_json(&value, crate::metadata::MAX_EXPORT_BYTES)
            .map_err(|_| self.failure(self.maximum.saturating_add(1)))?;
        drop(value);
        self.release(self.used - before - key.capacity());
        Ok(key)
    }
    pub(crate) fn owner(
        &mut self,
        owner: &rava_source::identity::ModuleIdentity,
    ) -> Result<rava_source::identity::ModuleIdentity, Diagnostic> {
        // The measured JSON record dominates this enum's strings and headers.
        self.reserve(self.measure(owner)?.storage.saturating_add(OBJECT_ENTRY))?;
        Ok(owner.clone())
    }
}

impl Drop for Budget {
    fn drop(&mut self) {
        if let Some(presentation) = &self.presentation {
            presentation.release_external(self.mirrored_bytes);
        }
    }
}

pub(crate) struct Measure {
    pub storage: usize,
    pub canonical: usize,
}

/// This serialization walks borrowed records. The formatter counts the storage
/// of the resulting Value tree, including map nodes and Vec growth; the writer
/// counts the canonical ASCII encoding. Neither creates a JSON Value or buffer.
pub(crate) fn measure<T: Serialize + ?Sized>(value: &T, maximum: usize) -> Result<Measure, usize> {
    struct State {
        storage: Cell<usize>,
        encoded: Cell<usize>,
        depth: Cell<usize>,
        maximum: usize,
    }
    impl State {
        fn add(&self, bytes: usize) -> io::Result<()> {
            let next = self.storage.get().saturating_add(bytes);
            self.storage.set(next);
            if next > self.maximum {
                Err(io::Error::other("interface storage limit"))
            } else {
                Ok(())
            }
        }
        fn enter(&self) -> io::Result<()> {
            let depth = self.depth.get() + 1;
            self.depth.set(depth);
            if depth > 128 {
                Err(io::Error::other("interface depth limit"))
            } else {
                Ok(())
            }
        }
    }
    struct Count<'a>(&'a State);
    impl Write for Count<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let next = self.0.encoded.get().saturating_add(bytes.len());
            self.0.encoded.set(next);
            if next > crate::metadata::MAX_EXPORT_BYTES {
                return Err(io::Error::other("interface encoding limit"));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    struct Accounting<'a>(&'a State);
    impl Formatter for Accounting<'_> {
        fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
            self.0.enter()?;
            self.0.add(4 * size_of::<Value>())?;
            writer.write_all(b"[")
        }
        fn begin_array_value<W: ?Sized + Write>(
            &mut self,
            writer: &mut W,
            first: bool,
        ) -> io::Result<()> {
            self.0.add(2 * size_of::<Value>())?;
            if first {
                Ok(())
            } else {
                writer.write_all(b",")
            }
        }
        fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
            self.0.depth.set(self.0.depth.get() - 1);
            writer.write_all(b"]")
        }
        fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
            self.0.enter()?;
            self.0.add(OBJECT_ROOT)?;
            writer.write_all(b"{")
        }
        fn begin_object_key<W: ?Sized + Write>(
            &mut self,
            writer: &mut W,
            first: bool,
        ) -> io::Result<()> {
            self.0.add(OBJECT_ENTRY)?;
            if first {
                Ok(())
            } else {
                writer.write_all(b",")
            }
        }
        fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
            self.0.depth.set(self.0.depth.get() - 1);
            writer.write_all(b"}")
        }
        fn write_string_fragment<W: ?Sized + Write>(
            &mut self,
            writer: &mut W,
            fragment: &str,
        ) -> io::Result<()> {
            self.0.add(fragment.len().saturating_mul(2))?;
            for c in fragment.chars() {
                if c.is_ascii() {
                    writer.write_all(&[c as u8])?;
                } else {
                    for _ in 0..c.len_utf16() {
                        writer.write_all(b"\\u0000")?;
                    }
                }
            }
            Ok(())
        }
        fn write_char_escape<W: ?Sized + Write>(
            &mut self,
            writer: &mut W,
            escape: serde_json::ser::CharEscape,
        ) -> io::Result<()> {
            self.0.add(2)?;
            serde_json::ser::CompactFormatter.write_char_escape(writer, escape)
        }
    }
    let state = State {
        storage: Cell::new(size_of::<Value>()),
        encoded: Cell::new(0),
        depth: Cell::new(0),
        maximum,
    };
    let mut count = Count(&state);
    if value
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut count,
            Accounting(&state),
        ))
        .is_err()
        || count.write_all(b"\n").is_err()
    {
        return Err(state.storage.get().max(maximum.saturating_add(1)));
    }
    Ok(Measure {
        storage: state.storage.get(),
        canonical: state.encoded.get(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_btree_comparisons_follow_exact_minimum_height_thresholds() {
        for (count, comparisons) in [
            (0, 0),
            (1, 1),
            (10, 10),
            (11, 11),
            (12, 12),
            (70, 22),
            (71, 33),
            (72, 33),
            (430, 33),
            (431, 44),
            (432, 44),
            (2590, 44),
            (2591, 55),
            (2592, 55),
        ] {
            assert_eq!(btree_comparisons(count), comparisons, "entries={count}");
        }
        // Independently evaluate the minimum-entry formula in a wider integer
        // rather than depending on the helper's threshold recurrence.
        for count in [usize::MAX - 1, usize::MAX] {
            let nodes = (0..usize::BITS)
                .take_while(|height| {
                    6u128
                        .checked_pow(*height)
                        .and_then(|power| power.checked_mul(2))
                        .and_then(|value| value.checked_sub(1))
                        .is_some_and(|minimum| minimum <= count as u128)
                })
                .count();
            assert_eq!(btree_comparisons(count), 11 * nodes);
        }
    }
    #[test]
    #[allow(clippy::mutable_key_type)] // The Cell counts comparisons; ordering uses only Key.0.
    fn pinned_tree_bound_covers_real_search_and_insertion_comparisons() {
        use std::{cmp::Ordering, collections::BTreeMap, rc::Rc};
        #[derive(Eq)]
        struct Key(usize, Rc<Cell<usize>>);
        impl PartialEq for Key {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }
        impl PartialOrd for Key {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }
        impl Ord for Key {
            fn cmp(&self, other: &Self) -> Ordering {
                self.1.set(self.1.get() + 1);
                self.0.cmp(&other.0)
            }
        }
        for count in [0, 1, 10, 11, 12, 70, 71, 72, 430, 431, 432] {
            for reverse in [false, true] {
                let compared = Rc::new(Cell::new(0));
                let mut map = BTreeMap::new();
                for step in 0..count {
                    let index = if reverse { count - 1 - step } else { step };
                    compared.set(0);
                    map.insert(Key(index * 2, Rc::clone(&compared)), index);
                    assert!(compared.get() <= btree_comparisons(step));
                }
                for index in 0..=count * 2 {
                    compared.set(0);
                    let found = map.get(&Key(index, Rc::clone(&compared)));
                    assert!(compared.get() <= btree_comparisons(count));
                    assert_eq!(
                        found.copied(),
                        (index % 2 == 0 && index / 2 < count).then_some(index / 2)
                    );
                }
            }
        }
    }
    #[test]
    fn borrowed_measurement_matches_canonical_bytes_and_exact_storage_boundary() {
        let value = serde_json::json!({"one":["é", "\u{7f}", "\n", "😀"],"two":17});
        let measured = measure(&value, MAXIMUM).unwrap();
        assert_eq!(
            measured.canonical,
            rava_source::canonical::encoded_len(&value, MAXIMUM).unwrap()
        );
        assert!(measure(&value, measured.storage).is_ok());
        assert!(measure(&value, measured.storage - 1).is_err());
    }
    #[test]
    fn projection_reserves_before_owned_serialization_and_keeps_prior_rows_live() {
        use rava_source::{SourceLimit, SourceStore};
        struct Counted<'a>(&'a Cell<usize>);
        impl Serialize for Counted<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.set(self.0.get() + 1);
                serializer.serialize_str("original")
            }
        }
        let source = SourceStore::default()
            .add("rava.toml", b"", SourceLimit::default())
            .unwrap();
        let count = Cell::new(0);
        let row = Counted(&count);
        let cost = measure(&row, MAXIMUM).unwrap().storage;
        count.set(0);
        let mut short = Budget::new(cost - 1, source.span(0..0).unwrap());
        assert!(short.value(&row).is_err());
        assert_eq!(count.get(), 1, "only the borrowed count pass ran");
        let mut exact = Budget::new(2 * cost, source.span(0..0).unwrap());
        exact.value(&row).unwrap();
        exact.value(&row).unwrap();
        assert_eq!(exact.used(), 2 * cost);
        assert!(exact.value(&row).is_err());
        assert_eq!(exact.used(), 2 * cost);
    }
    #[test]
    fn canonical_key_admits_unicode_buffer_overlap_before_owned_projection() {
        use rava_source::{SourceLimit, SourceStore};
        struct Counted<'a> {
            text: &'a str,
            calls: &'a Cell<usize>,
        }
        impl Serialize for Counted<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.calls.set(self.calls.get() + 1);
                serializer.serialize_str(self.text)
            }
        }
        let source = SourceStore::default()
            .add("model.rava", b"", SourceLimit::default())
            .unwrap();
        // Escaping expands this UTF-8 source past a geometric output boundary.
        let text = "😀".repeat(683);
        let calls = Cell::new(0);
        let row = Counted {
            text: &text,
            calls: &calls,
        };
        let measured = measure(&row, MAXIMUM).unwrap();
        let peak = 2 * measured.storage + 3 * measured.canonical;
        calls.set(0);
        let mut short = Budget::new(peak - 1, source.span(0..0).unwrap());
        assert!(short.key(&row).is_err());
        assert_eq!(calls.get(), 1, "only borrowed measurement ran");
        let mut exact = Budget::new(peak, source.span(0..0).unwrap());
        let key = exact.key(&row).unwrap();
        assert_eq!(key.len(), measured.canonical);
        assert_eq!(exact.peak(), peak);
        assert_eq!(exact.used(), key.capacity());
        assert_eq!(serde_json::from_slice::<String>(&key).unwrap(), text);
    }
    #[test]
    fn measurement_stops_before_visiting_late_fields_after_exhaustion() {
        struct Stop;
        impl Serialize for Stop {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeStruct;
                let mut object = s.serialize_struct("Stop", 2)?;
                object.serialize_field("first", &"x".repeat(64))?;
                panic!("the first field must exhaust this allowance before the second field");
            }
        }
        assert!(measure(&Stop, OBJECT_ROOT + size_of::<Value>()).is_err());
    }
}
