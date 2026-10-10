//! Execution budgets that bound inputs, each with a host setting read at
//! launch (Design 75 decision 5). Kernels whose work
//! follows from these bounds have no per-call work maximum: their ticks count
//! toward the opt-in execution-step budget, and they poll task cancellation
//! every `CANCELLATION_POLL_TICKS`.
use rava_source::diagnostic::configuration::ConfigurationError;

/// The ticks between two polls of task cancellation inside one kernel.
pub const CANCELLATION_POLL_TICKS: u64 = 65_536;
/// The smallest heap charge of one child reference: one record field.
pub const CHILD_REFERENCE_CHARGE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budgets {
    /// `String bytes`: the UTF-8 bytes of the largest String a kernel builds.
    pub string_bytes: usize,
    /// `collection entries`: the most elements of one collection a kernel reads.
    pub collection_entries: usize,
    /// `collection work`: the ticks of one pairwise scan (`unique values`,
    /// dictionary construction, `checked dictionary`, grouping, uniqueness,
    /// and the candidate search of Set and Dictionary equality); nothing else
    /// uses it.
    pub collection_work: usize,
    /// Work in one bounded pattern kernel, including constructing its result.
    pub pattern_work: usize,
    /// `record traversal edges`; absent, the heap budget divided by
    /// `CHILD_REFERENCE_CHARGE`, so no value within the memory budgets is
    /// refused.
    pub traversal_edges: Option<usize>,
    /// The bytes of one rendered entry result.
    pub render_bytes: usize,
    /// The values one rendered entry result may visit.
    pub render_values: usize,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            string_bytes: super::MAX_STRING_BYTES,
            collection_entries: 1_048_576,
            collection_work: 1_048_576,
            pattern_work: 16_777_216,
            traversal_edges: None,
            render_bytes: 4 * 1024 * 1024,
            render_values: 65_536,
        }
    }
}

impl Budgets {
    /// Read every budget's host setting through `lookup`, which returns the
    /// default for an unset name and refuses zero.
    pub fn from_lookup(
        mut lookup: impl FnMut(&str, u64) -> Result<u64, ConfigurationError>,
    ) -> Result<Self, ConfigurationError> {
        use rava_source::diagnostic::configuration::{Origin, size_value};
        let defaults = Self::default();
        let mut size = |name: &str, default: usize| -> Result<usize, ConfigurationError> {
            size_value(name, lookup(name, default as u64)?, Origin::Environment)
        };
        let traversal = size("RAVA_MAX_TRAVERSAL_EDGES", 0)?;
        Ok(Self {
            string_bytes: size("RAVA_MAX_STRING_BYTES", defaults.string_bytes)?,
            collection_entries: size("RAVA_MAX_COLLECTION_ENTRIES", defaults.collection_entries)?,
            collection_work: size("RAVA_MAX_COLLECTION_WORK", defaults.collection_work)?,
            pattern_work: size("RAVA_MAX_PATTERN_WORK", defaults.pattern_work)?,
            traversal_edges: (traversal > 0).then_some(traversal),
            render_bytes: size("RAVA_MAX_RENDER_BYTES", defaults.render_bytes)?,
            render_values: size("RAVA_MAX_RENDER_VALUES", defaults.render_values)?,
        })
    }

    /// The traversal edges a runtime with `heap_budget` admits.
    pub fn traversal_limit(&self, heap_budget: usize) -> usize {
        self.traversal_edges
            .unwrap_or(heap_budget / CHILD_REFERENCE_CHARGE)
            .max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::diagnostic::configuration::positive_value;

    #[test]
    fn every_budget_has_a_default_and_a_host_setting() {
        let unset =
            Budgets::from_lookup(|name, default| positive_value(name, None, default)).unwrap();
        assert_eq!(unset, Budgets::default());
        assert_eq!(unset.traversal_limit(64 * 1024 * 1024), 4_194_304);
        let set = Budgets::from_lookup(|name, default| {
            positive_value(name, Some("4096".as_ref()), default)
        })
        .unwrap();
        assert_eq!(set.string_bytes, 4096);
        assert_eq!(set.collection_entries, 4096);
        assert_eq!(set.collection_work, 4096);
        assert_eq!(set.pattern_work, 4096);
        assert_eq!(set.traversal_edges, Some(4096));
        assert_eq!(set.render_bytes, 4096);
        assert_eq!(set.render_values, 4096);
        assert_eq!(set.traversal_limit(64 * 1024 * 1024), 4096);
        // Zero is refused, as for every other budget.
        assert!(
            Budgets::from_lookup(|name, default| positive_value(name, Some("0".as_ref()), default))
                .is_err()
        );
    }
}
