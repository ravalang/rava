//! Structural retained storage and bounded shared-allocation measurement.
use super::super::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    mem::{align_of, align_of_val, size_of, size_of_val},
    sync::Arc,
};

const MAX_WALK_DEPTH: usize = 512;
const MAX_WALK_WORK: usize = MAX_INFERENCE_WORK;

pub(super) struct RetainedSize<'a> {
    maximum: usize,
    bytes: usize,
    peak: usize,
    scratch: Vec<usize>,
    traversal_bytes: usize,
    depth: usize,
    work: usize,
    span: Span,
    fragments: &'a dyn Fn(&rava_source::SourceFragment) -> bool,
}
impl<'a> RetainedSize<'a> {
    pub(super) fn new(
        maximum: usize,
        span: Span,
        fragments: &'a dyn Fn(&rava_source::SourceFragment) -> bool,
    ) -> Self {
        Self {
            maximum,
            bytes: 0,
            peak: 0,
            scratch: Vec::new(),
            traversal_bytes: 0,
            depth: 0,
            work: 0,
            span,
            fragments,
        }
    }
    fn failure(&self, resource: &'static str, maximum: usize, observed: usize) -> Diagnostic {
        crate::package::diagnostics::limit(
            resource,
            maximum as u64,
            observed as u64,
            Some(self.span),
        )
    }
    fn tick(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.work = self.work.saturating_add(count);
        if self.work > MAX_WALK_WORK {
            return Err(self.failure("checked-row storage work", MAX_WALK_WORK, self.work));
        }
        Ok(())
    }
    fn admit(&mut self, bytes: usize, scratch: usize) -> Result<(), Diagnostic> {
        let total = bytes
            .saturating_add(scratch)
            .saturating_add(self.traversal_bytes);
        if total > self.maximum {
            return Err(self.failure("checked-row metadata bytes", self.maximum, total));
        }
        self.peak = self.peak.max(total);
        Ok(())
    }
    pub(super) fn add(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        self.tick(1)?;
        let next = self.bytes.saturating_add(bytes);
        self.admit(
            next,
            self.scratch.capacity().saturating_mul(size_of::<usize>()),
        )?;
        self.bytes = next;
        Ok(())
    }
    pub(super) fn text(&mut self, text: &String) -> Result<(), Diagnostic> {
        self.add(text.capacity())
    }
    pub(super) fn vector<T>(&mut self, values: &Vec<T>) -> Result<(), Diagnostic> {
        self.add(values.capacity().saturating_mul(size_of::<T>()))
    }
    pub(super) fn boxed<T>(&mut self, _: &T) -> Result<(), Diagnostic> {
        self.add(size_of::<T>())
    }
    pub(super) fn map<K, V>(&mut self, values: &BTreeMap<K, V>) -> Result<(), Diagnostic> {
        self.tree::<K, V>(values.len())
    }
    pub(super) fn set<T>(&mut self, values: &BTreeSet<T>) -> Result<(), Diagnostic> {
        self.tree::<T, ()>(values.len())
    }
    fn tree<K, V>(&mut self, count: usize) -> Result<(), Diagnostic> {
        // Pinned Rust 1.96 B-tree nodes have eleven key/value slots and at
        // most twelve child pointers. Non-root nodes retain at least five
        // entries. Include an empty root and each field's alignment padding;
        // this remains an upper bound when the actual node is a leaf.
        let alignment = align_of::<K>()
            .max(align_of::<V>())
            .max(align_of::<usize>());
        let node = 13usize
            .saturating_mul(size_of::<usize>())
            .saturating_add(4)
            .saturating_add(11usize.saturating_mul(size_of::<K>().saturating_add(size_of::<V>())))
            .saturating_add(6usize.saturating_mul(alignment));
        let nodes = 1usize.saturating_add(count.saturating_sub(1) / 5);
        self.add(nodes.saturating_mul(node))
    }
    pub(super) fn walk<T>(
        &mut self,
        root: T,
        nested: bool,
        mut action: impl FnMut(T, &mut Self, &mut Pending<T>) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let previous_depth = self.depth;
        let previous_storage = self.traversal_bytes;
        let mut pending = Pending {
            values: Vec::new(),
            depth: previous_depth,
        };
        let result = (|| {
            pending.push(root, self, nested)?;
            while let Some((value, depth)) = pending.values.pop() {
                self.depth = depth;
                pending.depth = depth;
                action(value, self, &mut pending)?;
            }
            Ok(())
        })();
        drop(pending);
        self.traversal_bytes = previous_storage;
        self.depth = previous_depth;
        result
    }
    pub(super) fn fragment(
        &mut self,
        value: &rava_source::SourceFragment,
    ) -> Result<(), Diagnostic> {
        self.tick(1)?;
        if !(self.fragments)(value) {
            return Err(interface_concepts::reference_failure(
                "checked row source fragment",
                "The retained fragment must share its admitted original snapshot.",
                value.span(),
            ));
        }
        Ok(())
    }
    pub(super) fn shared<T: ?Sized>(
        &mut self,
        value: &Arc<T>,
        action: impl FnOnce(&mut Self, &T) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        if !self.retain_pointer(value)? {
            return Ok(());
        }
        let header = (2 * size_of::<usize>()).next_multiple_of(align_of_val(value.as_ref()));
        self.add(header.saturating_add(size_of_val(value.as_ref())))?;
        action(self, value.as_ref())
    }
    /// Admit an existing complete pointee receipt, sharing its Arc only once.
    pub(super) fn shared_receipt<T: ?Sized>(
        &mut self,
        value: &Arc<T>,
        receipt: usize,
    ) -> Result<(), Diagnostic> {
        if self.retain_pointer(value)? {
            let header = (2 * size_of::<usize>()).next_multiple_of(align_of_val(value.as_ref()));
            self.add(header.saturating_add(receipt))?;
        }
        Ok(())
    }
    /// The caller validates this exact allocation against a live external owner.
    pub(super) fn external_shared<T: ?Sized>(&mut self, value: &Arc<T>) -> Result<(), Diagnostic> {
        self.retain_pointer(value)?;
        Ok(())
    }
    fn retain_pointer<T: ?Sized>(&mut self, value: &Arc<T>) -> Result<bool, Diagnostic> {
        let pointer = Arc::as_ptr(value).cast::<()>() as usize;
        // Count-based bounds keep work independent of allocation addresses.
        let count = self.scratch.len();
        self.tick(if count == 0 {
            1
        } else {
            count.ilog2() as usize + 2
        })?;
        let index = match self.scratch.binary_search(&pointer) {
            Ok(_) => return Ok(false),
            Err(index) => index,
        };
        // Any insertion moves at most the complete retained prefix.
        self.tick(count.saturating_add(1))?;
        if self.scratch.len() == self.scratch.capacity() {
            let next = self.scratch.capacity().saturating_mul(2).max(8);
            let old_bytes = self.scratch.capacity().saturating_mul(size_of::<usize>());
            self.admit(
                self.bytes,
                old_bytes.saturating_add(next.saturating_mul(size_of::<usize>())),
            )?;
            self.scratch
                .try_reserve_exact(next - self.scratch.len())
                .map_err(|_| {
                    self.failure(
                        "checked-row metadata bytes",
                        self.maximum,
                        self.maximum.saturating_add(1),
                    )
                })?;
            self.admit(
                self.bytes,
                old_bytes
                    .saturating_add(self.scratch.capacity().saturating_mul(size_of::<usize>())),
            )?;
        }
        self.scratch.insert(index, pointer);
        Ok(true)
    }
    pub(super) fn span(&self) -> Span {
        self.span
    }
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
    pub(super) fn peak_bytes(&self) -> usize {
        self.peak
    }
}

/// Borrowed work items keep traversal independent of the host call stack.
/// Capacity and reallocation overlap share the retained owner's admission limit.
pub(super) struct Pending<T> {
    values: Vec<(T, usize)>,
    depth: usize,
}
impl<T> Pending<T> {
    pub(super) fn push(
        &mut self,
        value: T,
        size: &mut RetainedSize<'_>,
        nested: bool,
    ) -> Result<(), Diagnostic> {
        size.tick(1)?;
        let depth = self.depth + usize::from(nested);
        if depth > MAX_WALK_DEPTH {
            return Err(size.failure("checked-row storage depth", MAX_WALK_DEPTH, depth));
        }
        if self.values.len() == self.values.capacity() {
            let old = self
                .values
                .capacity()
                .saturating_mul(size_of::<(T, usize)>());
            let next = self.values.capacity().saturating_mul(2).max(8);
            let proposed = next.saturating_mul(size_of::<(T, usize)>());
            let arc_scratch = size.scratch.capacity().saturating_mul(size_of::<usize>());
            size.admit(size.bytes, arc_scratch.saturating_add(proposed))?;
            self.values
                .try_reserve_exact(next - self.values.len())
                .map_err(|_| {
                    size.failure(
                        "checked-row metadata bytes",
                        size.maximum,
                        size.maximum.saturating_add(1),
                    )
                })?;
            let actual = self
                .values
                .capacity()
                .saturating_mul(size_of::<(T, usize)>());
            size.admit(size.bytes, arc_scratch.saturating_add(actual))?;
            size.traversal_bytes = size.traversal_bytes - old + actual;
        }
        self.values.push((value, depth));
        Ok(())
    }
}
