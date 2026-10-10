//! Explicit caller limits retain construction peak and actual index capacities.
use super::*;

struct IndexSpare(usize);
impl IndexSpare {
    fn set(extra: usize) -> Self {
        Self(TEST_INDEX_SPARE.with(|value| value.replace(extra)))
    }
}
impl Drop for IndexSpare {
    fn drop(&mut self) {
        TEST_INDEX_SPARE.with(|value| value.set(self.0));
    }
}
fn sources(first: &SourceOwnership, empty: &SourceOwnership, spare: usize) -> Vec<SourceOwnership> {
    let mut sources = Vec::with_capacity(2 + spare);
    for source in [first, empty] {
        let mut source = source.clone();
        source.content_digest.reserve_exact(spare);
        source.declarations.reserve_exact(spare);
        if let ModuleIdentity::Project { domain } = &mut source.module {
            domain.reserve_exact(spare);
        }
        for declaration in &mut source.declarations {
            declaration.key.name.reserve_exact(spare);
            for name in &mut declaration.key.name {
                name.reserve_exact(spare);
            }
            if let ModuleIdentity::Project { domain } = &mut declaration.key.module {
                domain.reserve_exact(spare);
            }
        }
        sources.push(source);
    }
    sources
}
#[test]
fn explicit_metadata_limit_keeps_peak_and_checks_actual_index_excess() {
    let (mut store, first, key) = fixture();
    let empty = owner(
        snapshot(&mut store, "empty.rava", "domain Empty\r\n"),
        "Empty",
    );
    for spare in [0, 19] {
        let before = sources(&first, &empty, spare);
        let preflight = preflight(
            &before,
            &[],
            (before.capacity(), 0),
            MAX_SEMANTIC_FACTS,
            MAX_SCHEMA_BYTES,
            false,
        )
        .unwrap();
        let legacy = SourceOwnershipTable::new(sources(&first, &empty, spare)).unwrap();
        assert_eq!(legacy.metadata_bytes(), preflight);
        for extra in [0, 7] {
            let _index_spare = IndexSpare::set(extra);
            let table = SourceOwnershipTable::new_with_metadata_limit(
                sources(&first, &empty, spare),
                MAX_SCHEMA_BYTES,
            )
            .unwrap();
            let peak = table.metadata_bytes();
            assert_eq!(
                peak,
                preflight
                    + extra
                        * (size_of::<SnapshotIndex>()
                            + size_of::<usize>()
                            + size_of::<(usize, usize)>())
            );
            assert_eq!(table.sources.len(), 2);
            assert_eq!(table.snapshots.len(), 2);
            assert_eq!(table.declarations.len(), 1);
            assert_eq!(table.snapshots.capacity(), 2 + extra);
            assert_eq!(table.declarations.capacity(), 1 + extra);
            assert!(std::ptr::eq(
                table.declaration(&key).unwrap().snapshot(),
                first.snapshot.as_ref()
            ));
            let peak_receipt = preflight
                + extra * size_of::<usize>()
                + table.snapshots.capacity().saturating_sub(2) * size_of::<SnapshotIndex>()
                + table.declarations.capacity().saturating_sub(1) * size_of::<(usize, usize)>();
            assert_eq!(peak, peak_receipt);
            drop(table);
            for _ in 0..2 {
                let exact = SourceOwnershipTable::new_with_metadata_limit(
                    sources(&first, &empty, spare),
                    peak,
                )
                .unwrap();
                assert_eq!(exact.metadata_bytes(), peak);
                drop(exact);
                let error = SourceOwnershipTable::new_with_metadata_limit(
                    sources(&first, &empty, spare),
                    peak - 1,
                )
                .unwrap_err();
                assert_eq!(error.1.check, Check::SourceOwnershipBudgetExceeded);
                assert_eq!(
                    error.1.budget,
                    Some(("source ownership metadata bytes".into(), peak - 1, peak))
                );
            }
        }
        assert_eq!(TEST_INDEX_SPARE.with(|value| value.get()), 0);
    }
}
