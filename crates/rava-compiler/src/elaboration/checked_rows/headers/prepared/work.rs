//! Fallible sorting and one shared bounded preparation walk.
use super::*;
/// The work of preparing one package's imports, the bundled modules it admits
/// included. Design 118 sizes it at about two and a half times the complete
/// 24-module library (32,158,096 measured steps), extending Design 116's
/// whole-library allowance while retaining its shared work cursor.
pub(crate) const MAX_WORK: usize = 80_000_000;
pub(super) struct Work {
    used: usize,
    at: Span,
}
impl Work {
    pub(super) fn new(at: Span) -> Self {
        Self { used: 0, at }
    }
    pub(super) fn step(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.used = self.used.saturating_add(count);
        if self.used > MAX_WORK {
            #[cfg(test)]
            if std::env::var_os("RAVA_TRACE_PREPARED_WORK").is_some() {
                eprintln!(
                    "prepared refusal count={count}: {}",
                    std::backtrace::Backtrace::force_capture()
                );
            }
            return Err(crate::package::diagnostics::limit(
                "prepared import work",
                MAX_WORK as u64,
                self.used as u64,
                Some(self.at),
            ));
        }
        Ok(())
    }
    pub(super) fn owners(
        &mut self,
        a: &ModuleIdentity,
        b: &ModuleIdentity,
    ) -> Result<(), Diagnostic> {
        fn size(owner: &ModuleIdentity) -> usize {
            match owner {
                ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
                ModuleIdentity::Project { domain } => domain.len(),
                ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
                ModuleIdentity::Standard {
                    bundle_digest,
                    domain,
                } => bundle_digest.len() + domain.len(),
                ModuleIdentity::Local { instance, domain }
                | ModuleIdentity::Published { instance, domain } => instance.len() + domain.len(),
            }
        }
        self.step(1 + size(a) + size(b))
    }
    pub(super) fn keys(&mut self, a: &SymbolKey, b: &SymbolKey) -> Result<(), Diagnostic> {
        self.owners(&a.module, &b.module)?;
        self.step(
            a.name
                .iter()
                .chain(&b.name)
                .fold(1usize, |n, s| n.saturating_add(s.len())),
        )
    }
    /// Exact immutable identity needs one comparison; independent keys retain
    /// the complete existing prefix comparator and its admitted workspace.
    pub(super) fn compare_keys(
        &mut self,
        a: &SymbolKey,
        b: &SymbolKey,
    ) -> Result<Ordering, Diagnostic> {
        self.step(1)?;
        if std::ptr::eq(a, b) {
            return Ok(Ordering::Equal);
        }
        crate::package::local::LinkedSymbols::compare_key_with_work(a, b, &mut |n| self.step(n))
    }
    fn comparisons(count: usize) -> usize {
        if count == 0 {
            0
        } else {
            count.ilog2() as usize + 2
        }
    }
    /// A lexicographic key comparison inspects at most the query's byte prefix
    /// and its fields. Charging both query operands dominates the other key.
    #[cfg(test)]
    pub(super) fn key_lookup(&mut self, count: usize, key: &SymbolKey) -> Result<(), Diagnostic> {
        for _ in 0..Self::comparisons(count) {
            self.keys(key, key)?;
        }
        Ok(())
    }
    pub(super) fn tree_name_lookup(&mut self, count: usize, name: &str) -> Result<(), Diagnostic> {
        let comparisons = crate::package::interface::admission::btree_comparisons(count);
        self.step(comparisons.saturating_mul(name.len().saturating_mul(2).saturating_add(2)))
    }
    #[cfg(test)]
    pub(super) fn function_lookup(
        &mut self,
        count: usize,
        key: &SymbolKey,
    ) -> Result<(), Diagnostic> {
        self.key_lookup(count, key)?;
        // The raw body-query oracle compares the derivation and one ordinal.
        self.step(2 * Self::comparisons(count))
    }
    pub(super) fn snapshot_lookup(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.step(4 * Self::comparisons(count))
    }
    #[cfg(test)]
    pub(super) fn remaining(&self) -> usize {
        MAX_WORK.saturating_sub(self.used)
    }
    #[cfg(test)]
    pub(super) fn used(&self) -> usize {
        self.used
    }
}
/// Heap sorting has no auxiliary allocation and stops at the first work refusal.
pub(super) fn sort<T>(
    values: &mut [T],
    mut compare: impl FnMut(&T, &T) -> Result<Ordering, Diagnostic>,
) -> Result<(), Diagnostic> {
    fn sift<T>(
        values: &mut [T],
        mut root: usize,
        end: usize,
        compare: &mut impl FnMut(&T, &T) -> Result<Ordering, Diagnostic>,
    ) -> Result<(), Diagnostic> {
        loop {
            let left = root.saturating_mul(2).saturating_add(1);
            if left >= end {
                return Ok(());
            }
            let right = left + 1;
            let child = if right < end && compare(&values[left], &values[right])? == Ordering::Less
            {
                right
            } else {
                left
            };
            if compare(&values[root], &values[child])? != Ordering::Less {
                return Ok(());
            }
            values.swap(root, child);
            root = child;
        }
    }
    for root in (0..values.len() / 2).rev() {
        sift(values, root, values.len(), &mut compare)?;
    }
    for end in (1..values.len()).rev() {
        values.swap(0, end);
        sift(values, 0, end, &mut compare)?;
    }
    Ok(())
}
pub(super) fn find<T>(
    values: &[T],
    mut compare: impl FnMut(&T) -> Result<Ordering, Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    let (mut start, mut end) = (0, values.len());
    while start < end {
        let middle = start + (end - start) / 2;
        match compare(&values[middle])? {
            Ordering::Less => start = middle + 1,
            Ordering::Greater => end = middle,
            Ordering::Equal => return Ok(Some(middle)),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_original_keys_and_independent_clones_keep_exact_shared_work_boundaries() {
        let source = rava_source::SourceStore::default()
            .add(
                "key-identity.rava",
                b"domain App\n",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let at = source.span(0..0).unwrap();
        let key = SymbolKey {
            module: ModuleIdentity::Local {
                instance: "a".repeat(64),
                domain: "App".into(),
            },
            kind: rava_source::identity::SymbolKind::Function,
            name: vec!["original λ identity".into()],
        };
        let equal = key.clone();
        let mut foreign = key.clone();
        let ModuleIdentity::Local { instance, .. } = &mut foreign.module else {
            unreachable!()
        };
        *instance = "b".repeat(64);
        assert!(!std::ptr::eq(&key, &equal));
        let workspace = crate::package::local::LinkedSymbols::query_work_metadata_bytes();
        let mut budget = Budget::package(MAXIMUM, at, "key identity query workspace bytes");
        budget.reserve(4096 + workspace).unwrap();
        for other in [&key, &equal, &foreign] {
            let expected = key.cmp(other);
            let mut measured = Work::new(at);
            assert_eq!(measured.compare_keys(&key, other).unwrap(), expected);
            let steps = MAX_WORK - measured.remaining();
            if std::ptr::eq(&key, other) {
                assert_eq!(steps, 1);
            } else {
                assert!(steps > 1);
            }
            for shortage in [0usize, 1] {
                let mut work = Work::new(at);
                work.step(MAX_WORK - steps + shortage).unwrap();
                let result = work.compare_keys(&key, other);
                if shortage == 0 {
                    assert_eq!(result.unwrap(), expected);
                } else {
                    let error = result.err().unwrap();
                    assert_eq!(error.code, "E_LIMIT");
                    assert!(error.labels.iter().any(|label| label.span == at));
                    error.explanation.as_ref().unwrap().validate().unwrap();
                }
                assert_eq!(work.remaining(), 0);
                assert_eq!(work.step(1).err().unwrap().code, "E_LIMIT");
            }
        }
        assert_eq!(key, equal);
        assert_ne!(key, foreign);
    }

    #[test]
    fn charged_long_key_heap_sort_keeps_ordinary_order_and_exact_shared_work_refusal() {
        let source = rava_source::SourceStore::default()
            .add(
                "header-sort.rava",
                b"domain App\n",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let at = source.span(0..0).unwrap();
        let keys: Vec<_> = (0..31)
            .rev()
            .map(|ordinal| SymbolKey {
                module: ModuleIdentity::Local {
                    instance: "a".repeat(64),
                    domain: "App".into(),
                },
                kind: rava_source::identity::SymbolKind::Function,
                name: vec![format!("{ordinal:03}_{}", "λ".repeat(512))],
            })
            .collect();
        let original: Vec<_> = keys.iter().collect();
        let mut expected = original.clone();
        expected.sort();
        let workspace = crate::package::local::LinkedSymbols::query_work_metadata_bytes()
            + 3 * original.capacity() * size_of::<&SymbolKey>()
            + size_of::<Work>();
        let mut budget = Budget::package(MAXIMUM, at, "header ordering workspace bytes");
        budget.reserve(8192 + workspace).unwrap();
        let mut values = original.clone();
        let mut measured = Work::new(at);
        sort(&mut values, |left, right| {
            measured.compare_keys(left, right)
        })
        .unwrap();
        let steps = MAX_WORK - measured.remaining();
        assert_eq!(values, expected);
        let mut legacy = original.clone();
        let mut bound = Work::new(at);
        sort(&mut legacy, |left, right| {
            bound.keys(left, right)?;
            Ok(left.cmp(right))
        })
        .unwrap();
        assert_eq!(legacy, expected);
        assert!(steps < MAX_WORK - bound.remaining());
        for shortage in [0usize, 1] {
            let mut work = Work::new(at);
            work.step(MAX_WORK - steps + shortage).unwrap();
            let mut actual = original.clone();
            let result = sort(&mut actual, |left, right| work.compare_keys(left, right));
            if shortage == 0 {
                assert_eq!(actual, expected);
                assert_eq!(work.remaining(), 0);
            } else {
                let error = result.err().unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert!(error.labels.iter().any(|label| label.span == at));
                error.explanation.as_ref().unwrap().validate().unwrap();
                assert_eq!(work.remaining(), 0);
                for key in &actual {
                    assert!(original.iter().any(|owner| std::ptr::eq(*key, *owner)));
                }
            }
        }
        assert_eq!(keys.iter().collect::<Vec<_>>(), original);
    }

    #[test]
    fn pinned_tree_query_keeps_both_byte_prefixes_on_the_existing_work_cursor() {
        let source = rava_source::SourceStore::default()
            .add(
                "prepared-query-λ.rava",
                b"domain App\n",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let at = source.span(0..0).unwrap();
        let name = "λ.lookup";
        assert_eq!(name.len(), 9);
        let query_steps = 33 * 20; // 71 entries: three nodes, two byte prefixes.
        for shortage in [0, 1] {
            let mut work = Work::new(at);
            work.step(MAX_WORK - query_steps + shortage).unwrap();
            let remaining = work.remaining();
            work.tree_name_lookup(0, name).unwrap();
            assert_eq!(work.remaining(), remaining);
            let result = work.tree_name_lookup(71, name);
            assert_eq!(result.is_ok(), shortage == 0);
            if let Err(error) = result {
                assert_eq!(error.code, "E_LIMIT");
                error.explanation.as_ref().unwrap().validate().unwrap();
                assert!(error.labels.iter().any(|label| label.span == at));
            }
            assert_eq!(work.remaining(), 0);
            assert_eq!(work.step(1).err().unwrap().code, "E_LIMIT");
        }
    }
}
