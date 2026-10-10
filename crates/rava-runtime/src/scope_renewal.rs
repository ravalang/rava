//! Incremental renewal of immutable graphs (Design 127).
use super::*;

// An admitted graph cannot have this many incoming edges. Used only during
// preflight, and restored before committing reference counts or returning.
const DISCOVERED: usize = usize::MAX;

#[derive(Default)]
struct RenewalWork {
    first: Option<usize>,
    last: Option<usize>,
    len: usize,
}
impl RenewalWork {
    fn push(&mut self, slots: &mut [Slot], index: usize) {
        slots[index].renewal_next = usize::MAX;
        if let Some(last) = self.last {
            slots[last].renewal_next = index;
        } else {
            self.first = Some(index);
        }
        self.last = Some(index);
        self.len += 1;
    }
    fn next(slots: &[Slot], index: usize) -> Option<usize> {
        (slots[index].renewal_next != usize::MAX).then_some(slots[index].renewal_next)
    }
}

impl Runtime {
    pub(super) fn incremental_renewal(&self) -> bool {
        !self.mutable
            && self.limits.steps.is_none()
            && self.budgets.traversal_edges.is_none()
            && self.kernels == 0
            && self.collection_work.is_none()
            && self.pattern_work.is_none()
    }

    /// Read one child without allocating a second copy of the field vector.
    fn renewal_child(&self, index: usize, field: usize) -> Option<(u64, u32)> {
        match self.slots[index].value.as_ref().expect("live renewal node") {
            ManagedValue::Record(record) => record.fields.get(field).map(|value| {
                let schema = &self.schemas[(record.kind - RECORD_KIND_BASE) as usize];
                (
                    value.expect("sealed field"),
                    schema.fields[field].kind.expect("sealed field kind"),
                )
            }),
            ManagedValue::Variant(value) if field == 0 => value.payload.map(|payload| {
                let schema = &self.variant_schemas[(value.kind - VARIANT_KIND_BASE) as usize];
                (
                    payload,
                    schema.cases[value.case].payload_kind.expect("sealed case"),
                )
            }),
            _ => None,
        }
    }

    fn renewal_discover(&mut self, index: usize, owner: u64, work: &mut RenewalWork) {
        let slot = &mut self.slots[index];
        if slot.owner == owner && slot.retained_references == 0 {
            slot.retained_references = DISCOVERED;
            work.push(&mut self.slots, index);
        }
    }

    pub(super) fn renew_immutable(
        &mut self,
        result: u64,
        kind: u32,
        owner: u64,
    ) -> Result<u64, RuntimeError> {
        let root = if records::managed(kind) {
            let index = self.index(result)?;
            (self.slots[index].owner == owner).then_some(index)
        } else {
            None
        };
        self.renew_immutable_inner(result, root, owner, &mut RenewalWork::default())
    }

    fn renew_immutable_inner(
        &mut self,
        result: u64,
        root: Option<usize>,
        owner: u64,
        work: &mut RenewalWork,
    ) -> Result<u64, RuntimeError> {
        let frame = self.frames.last().expect("validated frame");
        let owned_len = frame.owned.len();
        let fresh_start = frame.fresh_start;
        let previous_root = frame.retained_root;
        if let Some(index) = root {
            self.renewal_discover(index, owner, work);
        }
        let checked = (|| {
            let mut cursor = work.first;
            while let Some(index) = cursor {
                let handle = ((self.slots[index].generation as u64) << 32) | index as u64;
                let kind = self.actual_kind(handle)?;
                #[cfg(test)]
                {
                    self.renewal_counts.0 += 1;
                }
                if kind >= RECORD_KIND_BASE {
                    self.tick()?;
                    let mut field = 0;
                    while let Some((child, kind)) = self.renewal_child(index, field) {
                        self.validate_value(child, kind)?;
                        if records::managed(kind) {
                            self.renewal_discover(self.index(child)?, owner, work);
                        }
                        field += 1;
                    }
                }
                cursor = RenewalWork::next(&self.slots, index);
            }
            self.tick()
        })();
        // Both successful and failed preflight leave ordinary zero counts.
        let mut cursor = work.first;
        while let Some(index) = cursor {
            self.slots[index].retained_references = 0;
            cursor = RenewalWork::next(&self.slots, index);
        }
        checked?;

        // Add every new edge before removing any old edge. Shared descendants
        // retain their counts and are never expanded again in this phase.
        if let Some(index) = root {
            self.slots[index].retained_references += 1;
        }
        let mut cursor = work.first;
        while let Some(index) = cursor {
            let mut field = 0;
            while let Some((child, kind)) = self.renewal_child(index, field) {
                if records::managed(kind) {
                    let child = self.index(child).expect("preflight validated child");
                    if self.slots[child].owner == owner {
                        self.slots[child].retained_references += 1;
                    }
                }
                field += 1;
            }
            cursor = RenewalWork::next(&self.slots, index);
        }
        *work = RenewalWork::default();
        if let Some(previous) = previous_root {
            let index = self.index(previous).expect("retained root is live");
            self.renewal_remove_reference(index, work);
        }
        let mut cursor = work.first;
        while let Some(index) = cursor {
            let mut field = 0;
            while let Some((child, kind)) = self.renewal_child(index, field) {
                if records::managed(kind) {
                    let child = self.index(child).expect("retained child is live");
                    if self.slots[child].owner == owner {
                        self.renewal_remove_reference(child, work);
                    }
                }
                field += 1;
            }
            cursor = RenewalWork::next(&self.slots, index);
        }
        // Only new allocations can be untracked garbage. Previous survivors
        // were handled by zero-count propagation above.
        for position in fresh_start..owned_len {
            let handle = self.frames.last().expect("live frame").owned[position];
            let index = self.index(handle).expect("owned slot is live");
            if self.slots[index].retained_references == 0 {
                work.push(&mut self.slots, index);
            }
        }
        #[cfg(test)]
        {
            self.renewal_counts.1 += owned_len - fresh_start;
            self.renewal_counts.2 += work.len;
        }
        let mut cursor = work.first;
        while let Some(index) = cursor {
            cursor = RenewalWork::next(&self.slots, index);
            let position = self.slots[index].owned_position;
            let frame = self.frames.last_mut().expect("live frame");
            let handle = frame.owned.swap_remove(position);
            if let Some(&moved) = frame.owned.get(position) {
                self.slots[(moved & 0xffff_ffff) as usize].owned_position = position;
            }
            self.release(handle)?;
        }
        let frame = self.frames.last_mut().expect("live frame");
        frame.retained_root = root.map(|_| result);
        frame.fresh_start = frame.owned.len();
        Ok(result)
    }

    fn renewal_remove_reference(&mut self, index: usize, work: &mut RenewalWork) {
        let count = &mut self.slots[index].retained_references;
        debug_assert!(*count > 0 && *count != DISCOVERED);
        *count -= 1;
        if *count == 0 {
            work.push(&mut self.slots, index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LINK: u32 = RECORD_KIND_BASE;
    const LIST: u32 = VARIANT_KIND_BASE;

    fn runtime(full: bool) -> Runtime {
        let mut r = Runtime::default();
        if full {
            r.budgets.traversal_edges = Some(1_000_000);
        }
        r.schema_begin(LINK, 3).unwrap();
        for ch in "Link".chars() {
            r.schema_name(LINK, None, ch as u32).unwrap();
        }
        for (i, (name, kind)) in [("value", 0), ("left", LIST), ("right", LIST)]
            .into_iter()
            .enumerate()
        {
            for ch in name.chars() {
                r.schema_name(LINK, Some(i), ch as u32).unwrap();
            }
            r.schema_field(LINK, i, kind).unwrap();
        }
        r.variant_schema_begin(LIST, 2).unwrap();
        for (case, name) in [(None, "Chain"), (Some(0), "Empty"), (Some(1), "Node")] {
            for ch in name.chars() {
                r.variant_schema_name(LIST, case, ch as u32).unwrap();
            }
        }
        r.variant_schema_case(LIST, 0, NO_PAYLOAD).unwrap();
        r.variant_schema_case(LIST, 1, LINK).unwrap();
        r.enter().unwrap();
        assert!(!r.mutable);
        r
    }

    fn empty(r: &mut Runtime) -> Handle {
        r.new_variant(LIST, 0, 0, NO_PAYLOAD).unwrap()
    }

    fn node(r: &mut Runtime, n: i64, left: Handle, right: Handle) -> Handle {
        let value = r.allocate(BigInt::from(n)).unwrap();
        let link = r.start_record(LINK).unwrap();
        for (i, (value, kind)) in [(value, 0), (left, LIST), (right, LIST)]
            .into_iter()
            .enumerate()
        {
            r.record_set(link, i, value, kind).unwrap();
        }
        r.seal_record(link).unwrap();
        r.new_variant(LIST, 1, link, LINK).unwrap()
    }

    fn tail(r: &Runtime, root: Handle) -> Handle {
        let link = r.variant(root, LIST).unwrap().payload.unwrap();
        r.record(link, LINK).unwrap().fields[1].unwrap()
    }

    fn check_graph(r: &mut Runtime, root: Handle) {
        let frame = r.frames.last().unwrap();
        let owner = frame.id;
        let owned = frame.owned.iter().copied().collect::<BTreeSet<_>>();
        let reached = r.reachable(root, Some(owner)).unwrap();
        assert_eq!(owned, reached);
        for (position, &handle) in r.frames.last().unwrap().owned.iter().enumerate() {
            assert_eq!(r.slots[r.index(handle).unwrap()].owned_position, position);
        }
    }

    #[test]
    fn shared_growing_shrinking_and_replaced_graphs_match_full_collection() {
        let mut fast = runtime(false);
        let mut full = runtime(true);
        let mut a = empty(&mut fast);
        let mut b = empty(&mut full);
        for cycle in 0..4 {
            for n in 0..128 {
                // Duplicate edges and garbage exercise graph sharing and fresh scans.
                a = node(&mut fast, n, a, a);
                b = node(&mut full, n, b, b);
                fast.allocate(BigInt::from(-1)).unwrap();
                full.allocate(BigInt::from(-1)).unwrap();
                fast.renew(a, LIST).unwrap();
                full.renew(b, LIST).unwrap();
                assert_eq!(fast.live_values(), full.live_values());
                assert_eq!(fast.charged_bytes(), full.charged_bytes());
                check_graph(&mut fast, a);
            }
            for _ in 0..128 {
                let old = a;
                a = tail(&fast, a);
                b = tail(&full, b);
                fast.renew(a, LIST).unwrap();
                full.renew(b, LIST).unwrap();
                assert!(fast.index(old).is_err());
                assert_eq!(fast.live_values(), full.live_values());
                assert_eq!(fast.charged_bytes(), full.charged_bytes());
                check_graph(&mut fast, a);
            }
            let old = a;
            a = empty(&mut fast);
            b = empty(&mut full);
            fast.renew(a, LIST).unwrap();
            full.renew(b, LIST).unwrap();
            assert!(fast.index(old).is_err(), "cycle {cycle}");
        }
        fast.renew(0, 2).unwrap();
        full.renew(0, 2).unwrap();
        assert_eq!(fast.live_values(), 0);
        assert_eq!(fast.charged_bytes(), full.charged_bytes());
    }

    #[test]
    fn renewal_visits_and_owned_scans_are_linear_through_ten_thousand_nodes() {
        for length in [64, 128, 256, 512, 1024, 10_000] {
            let mut r = runtime(false);
            let mut root = empty(&mut r);
            for n in 0..length {
                root = node(&mut r, n, root, root);
                r.renew(root, LIST).unwrap();
            }
            assert_eq!(
                r.renewal_counts,
                (3 * length as usize + 1, 3 * length as usize + 1, 0)
            );
            for _ in 0..length {
                root = tail(&r, root);
                r.renew(root, LIST).unwrap();
            }
            assert_eq!(r.renewal_counts.2, 3 * length as usize);
            assert_eq!(r.live_values(), 1);
        }
    }

    #[test]
    fn preflight_failure_preserves_retained_state_and_allows_retry() {
        let mut r = runtime(false);
        let old = empty(&mut r);
        r.renew(old, LIST).unwrap();
        let root = node(&mut r, 1, old, old);
        let link = r.variant(root, LIST).unwrap().payload.unwrap();
        let index = r.index(link).unwrap();
        let before = (r.live_values(), r.charged_bytes());
        let Some(ManagedValue::Record(record)) = &mut r.slots[index].value else {
            unreachable!()
        };
        record.fields[2] = Some(0);
        assert_eq!(r.renew(root, LIST), Err(RuntimeError::InvalidHandle));
        assert_eq!(before, (r.live_values(), r.charged_bytes()));
        assert_eq!(r.frames.last().unwrap().retained_root, Some(old));
        assert!(r.slots.iter().all(|s| s.retained_references != DISCOVERED));
        let Some(ManagedValue::Record(record)) = &mut r.slots[index].value else {
            unreachable!()
        };
        record.fields[2] = Some(old);
        r.renew(root, LIST).unwrap();
        check_graph(&mut r, root);
    }

    #[test]
    fn scope_transfer_ancestor_borrows_and_rollback_preserve_tracking() {
        let mut r = runtime(false);
        let ancestor = empty(&mut r);
        r.renew(ancestor, LIST).unwrap();
        r.enter().unwrap();
        let child = node(&mut r, 1, ancestor, ancestor);
        r.renew(child, LIST).unwrap();
        check_graph(&mut r, child);
        r.leave(child, LIST).unwrap();
        r.renew(child, LIST).unwrap();
        check_graph(&mut r, child);
        let before = (r.live_values(), r.charged_bytes());
        let failed = r.collection_transaction(|r| {
            node(r, 2, child, child);
            Err(RuntimeError::InvalidKind)
        });
        assert_eq!(failed, Err(RuntimeError::InvalidKind));
        assert_eq!(before, (r.live_values(), r.charged_bytes()));
        r.renew(child, LIST).unwrap();
        check_graph(&mut r, child);
        r.tail_begin().unwrap();
        r.tail_keep(child).unwrap();
        r.tail_exit().unwrap();
        r.enter().unwrap();
        r.renew(child, LIST).unwrap();
        check_graph(&mut r, child);
    }

    #[test]
    fn explicit_limits_use_full_collection_and_can_return_to_incremental() {
        let mut r = runtime(false);
        let mut root = empty(&mut r);
        r.renew(root, LIST).unwrap();
        r.budgets.traversal_edges = Some(4);
        root = node(&mut r, 1, root, root);
        assert!(!r.incremental_renewal());
        assert!(matches!(r.renew(root, LIST), Err(RuntimeError::Limit(_))));
        r.budgets.traversal_edges = Some(5);
        r.renew(root, LIST).unwrap();
        assert_eq!(r.frames.last().unwrap().retained_root, None);
        r.budgets.traversal_edges = None;
        r.renew(root, LIST).unwrap();
        check_graph(&mut r, root);
        r.limits.steps = Some(r.steps);
        assert!(!r.incremental_renewal());
        assert!(matches!(r.renew(root, LIST), Err(RuntimeError::Limit(_))));
    }

    #[test]
    fn replacement_with_fresh_garbage_keeps_swapped_owned_positions_valid() {
        let mut r = runtime(false);
        let old = empty(&mut r);
        r.renew(old, LIST).unwrap();
        let next = empty(&mut r);
        let garbage = r.allocate(BigInt::from(42)).unwrap();
        assert_eq!(r.frames.last().unwrap().owned, [old, next, garbage]);
        r.renew(next, LIST).unwrap();
        assert!(r.index(old).is_err());
        assert!(r.index(garbage).is_err());
        assert_eq!(r.live_values(), 1);
        check_graph(&mut r, next);
        let shared = node(&mut r, 1, next, next);
        r.renew(shared, LIST).unwrap();
        check_graph(&mut r, shared);
    }

    #[test]
    fn unreachable_fresh_aggregate_never_contributes_retained_child_counts() {
        let mut r = runtime(false);
        let leaf = empty(&mut r);
        let root = node(&mut r, 1, leaf, leaf);
        r.renew(root, LIST).unwrap();
        let before = (r.live_values(), r.charged_bytes());
        let count = r.slots[r.index(leaf).unwrap()].retained_references;
        let garbage = node(&mut r, 2, root, leaf);
        r.renew(root, LIST).unwrap();
        assert!(r.index(garbage).is_err());
        assert_eq!(before, (r.live_values(), r.charged_bytes()));
        assert_eq!(r.slots[r.index(leaf).unwrap()].retained_references, count);
        r.renew(leaf, LIST).unwrap();
        assert_eq!(r.live_values(), 1);
        check_graph(&mut r, leaf);
    }

    #[test]
    fn fixed_slot_and_renewal_bookkeeping_fit_the_existing_base_charge() {
        // Counts, position and work link reside in the slot. No separate
        // scratch allocation, reallocation overlap or retained scratch capacity.
        assert!(std::mem::size_of::<Slot>() + std::mem::size_of::<Handle>() <= 128);
    }
}
