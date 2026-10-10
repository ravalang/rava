//! Iterative structural comparison, including unordered carriers and shared graphs.
use super::*;
use std::collections::BTreeMap;

type Compared = (u64, u64, u32);
type EqualityEntries = (Vec<(u64, Option<u64>)>, u32, Option<u32>);
#[derive(Debug)]
struct Search {
    left: Vec<(u64, Option<u64>)>,
    right: Vec<(u64, Option<u64>)>,
    used: Vec<bool>,
    i: usize,
    j: usize,
    key: u32,
    value: Option<u32>,
}
enum Task {
    Compare(u64, u64, u32),
    Remember(Compared),
    All(Vec<Compared>, usize),
    AllResult(Vec<Compared>, usize),
    Seek(Box<Search>),
    Candidate(Box<Search>),
    ValueResult(Box<Search>),
}
impl Runtime {
    pub(super) fn values_equal(&mut self, a: u64, b: u64, kind: u32) -> Result<bool, RuntimeError> {
        let outer = self.kernels == 0;
        let saved_bytes = self.collection_temporary;
        if outer {
            self.collection_temporary = 0;
        }
        self.kernels += 1;
        let result = self.equal_iterative(a, b, kind);
        self.kernels -= 1;
        self.collection_temporary = saved_bytes;
        result
    }
    fn equality_entries(
        &mut self,
        handle: u64,
        kind: u32,
    ) -> Result<EqualityEntries, RuntimeError> {
        let (values, element) = self.carrier_values(handle, kind)?;
        let mut entries = self.vector(values.len())?;
        if self.role(kind) == 9 {
            entries.extend(values.into_iter().map(|v| (v, None)));
            Ok((entries, element, None))
        } else {
            let key = self.field_kind(element, 0)?;
            let value = self.field_kind(element, 1)?;
            for pair in values {
                entries.push((
                    self.project_record(pair, element, 0, key)?,
                    Some(self.project_record(pair, element, 1, value)?),
                ));
            }
            Ok((entries, key, Some(value)))
        }
    }
    /// Structural equality. Aligned record, variant and list children count
    /// as `record traversal edges`; each pair is compared once. Only the
    /// candidate search of Sets and Dictionaries is a pairwise scan, under the
    /// `collection work` maximum (Design 75 decision 5).
    fn equal_iterative(&mut self, a: u64, b: u64, kind: u32) -> Result<bool, RuntimeError> {
        let mut tasks = vec![Task::Compare(a, b, kind)];
        let mut result = true;
        let mut known = BTreeMap::<Compared, bool>::new();
        let mut active = BTreeSet::<Compared>::new();
        let traversal = self.traversal_limit();
        let mut edges = 0usize;
        let mut searching = 0usize;
        let mut pairwise = 0usize;
        while let Some(task) = tasks.pop() {
            self.tick()?;
            if searching > 0 {
                pairwise += 1;
                if pairwise > self.budgets.collection_work {
                    return Err(RuntimeError::budget(
                        "collection work",
                        self.budgets.collection_work as u64,
                        Some(pairwise as u64),
                    ));
                }
            }
            match task {
                Task::Compare(a, b, kind) => {
                    self.check_raw_comparison(kind, false)?;
                    self.validate_value(a, kind)?;
                    self.validate_value(b, kind)?;
                    if self.unequal_types.contains(&kind) {
                        return Err(RuntimeError::InvalidKind);
                    }
                    if self.role(kind) == 37 {
                        result = self.arguments_equal(a, b, kind)?;
                        continue;
                    }
                    // A carrier without equality, such as a Generator (Design
                    // 64 section 2), is never compared.
                    if rava_core::standard::carrier_role(self.role(kind))
                        .is_some_and(|carrier| !carrier.equality)
                    {
                        return Err(RuntimeError::InvalidKind);
                    }
                    if self.role(kind) == 33 && self.display_type(kind, "") == "Bytes" {
                        result = self
                            .byte_buffers
                            .get(&a)
                            .ok_or(RuntimeError::InvalidHandle)?
                            == self
                                .byte_buffers
                                .get(&b)
                                .ok_or(RuntimeError::InvalidHandle)?;
                        continue;
                    }
                    if a == b {
                        result = true;
                        continue;
                    }
                    if kind < RECORD_KIND_BASE {
                        result = match kind {
                            0 => self.get(a)? == self.get(b)?,
                            1 | 2 => false,
                            3 => {
                                self.number_work_limit(a, b)?;
                                self.get_number(a)? == self.get_number(b)?
                            }
                            4 => self.get_string(a)? == self.get_string(b)?,
                            _ => return Err(RuntimeError::InvalidKind),
                        };
                        continue;
                    }
                    let key = if a < b { (a, b, kind) } else { (b, a, kind) };
                    if let Some(value) = known.get(&key) {
                        result = *value;
                        continue;
                    }
                    if !active.insert(key) {
                        return Err(RuntimeError::Internal(
                            crate::checks::Check::CyclicImmutableValue,
                        ));
                    }
                    self.temporary(1, 96)?;
                    tasks.push(Task::Remember(key));
                    if [9, 10].contains(&self.role(kind)) {
                        let (left, key_kind, value_kind) = self.equality_entries(a, kind)?;
                        let (right, _, _) = self.equality_entries(b, kind)?;
                        if left.len() != right.len() {
                            result = false;
                            continue;
                        }
                        let mut used = self.vector(right.len())?;
                        used.resize(right.len(), false);
                        searching += 1;
                        tasks.push(Task::Seek(Box::new(Search {
                            left,
                            right,
                            used,
                            i: 0,
                            j: 0,
                            key: key_kind,
                            value: value_kind,
                        })));
                    } else {
                        if kind >= VARIANT_KIND_BASE
                            && self.variant(a, kind)?.case != self.variant(b, kind)?.case
                        {
                            result = false;
                            continue;
                        }
                        let left = self.aggregate_children(a, kind)?;
                        let right = self.aggregate_children(b, kind)?;
                        if left.len() != right.len() {
                            return Err(RuntimeError::InvalidKind);
                        }
                        edges = edges
                            .checked_add(left.len())
                            .filter(|edges| *edges <= traversal)
                            .ok_or(RuntimeError::budget(
                                "record traversal edges",
                                traversal as u64,
                                edges.checked_add(left.len()).map(|n| n as u64),
                            ))?;
                        let mut pairs = self.vector(left.len())?;
                        for ((a, k), (b, rk)) in left.into_iter().zip(right) {
                            if k != rk {
                                return Err(RuntimeError::InvalidKind);
                            }
                            pairs.push((a, b, k));
                        }
                        tasks.push(Task::All(pairs, 0));
                    }
                }
                Task::Remember(key) => {
                    active.remove(&key);
                    known.insert(key, result);
                }
                Task::All(pairs, index) => {
                    if index == pairs.len() {
                        result = true;
                    } else {
                        let (a, b, k) = pairs[index];
                        tasks.push(Task::AllResult(pairs, index + 1));
                        tasks.push(Task::Compare(a, b, k));
                    }
                }
                Task::AllResult(pairs, index) => {
                    if result {
                        tasks.push(Task::All(pairs, index));
                    }
                }
                Task::Seek(mut search) => {
                    if search.i == search.left.len() {
                        searching -= 1;
                        result = true;
                        continue;
                    }
                    while search.j < search.right.len() && search.used[search.j] {
                        search.j += 1;
                    }
                    if search.j == search.right.len() {
                        searching -= 1;
                        result = false;
                        continue;
                    }
                    let a = search.left[search.i].0;
                    let b = search.right[search.j].0;
                    let k = search.key;
                    tasks.push(Task::Candidate(search));
                    tasks.push(Task::Compare(a, b, k));
                }
                Task::Candidate(mut search) => {
                    if !result {
                        search.j += 1;
                        tasks.push(Task::Seek(search));
                    } else if let Some(kind) = search.value {
                        let a = search.left[search.i].1.ok_or(RuntimeError::InvalidKind)?;
                        let b = search.right[search.j].1.ok_or(RuntimeError::InvalidKind)?;
                        tasks.push(Task::ValueResult(search));
                        tasks.push(Task::Compare(a, b, kind));
                    } else {
                        search.used[search.j] = true;
                        search.i += 1;
                        search.j = 0;
                        tasks.push(Task::Seek(search));
                    }
                }
                Task::ValueResult(mut search) => {
                    if result {
                        search.used[search.j] = true;
                        search.i += 1;
                        search.j = 0;
                        tasks.push(Task::Seek(search));
                    } else {
                        searching -= 1;
                    }
                }
            }
        }
        Ok(result)
    }
}
