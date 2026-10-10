//! Fallible index comparisons borrow the caller's retained work cursor.
use super::*;
use std::cmp::Ordering;

pub(super) type Callback<'a, E> = &'a mut dyn FnMut(usize) -> Result<(), E>;
pub(super) struct Work<'a, E> {
    pub(super) callback: Option<Callback<'a, E>>,
}
impl<E> Work<'_, E> {
    pub(super) fn step(&mut self, count: usize) -> Result<(), E> {
        match self.callback.as_deref_mut() {
            Some(callback) => callback(count),
            None => Ok(()),
        }
    }
    pub(super) fn metered(&self) -> bool {
        self.callback.is_some()
    }
    pub(super) fn bytes(&mut self, a: &[u8], b: &[u8]) -> Result<Ordering, E> {
        if self.metered() {
            bytes(a, b, &mut |n| self.step(n))
        } else {
            Ok(a.cmp(b))
        }
    }
    pub(super) fn owner(&mut self, a: &ModuleIdentity, b: &ModuleIdentity) -> Result<Ordering, E> {
        if self.metered() {
            owner(a, b, &mut |n| self.step(n))
        } else {
            Ok(a.cmp(b))
        }
    }
    pub(super) fn key(&mut self, a: &SymbolKey, b: &SymbolKey) -> Result<Ordering, E> {
        if self.metered() {
            key(a, b, &mut |n| self.step(n))
        } else {
            Ok(a.cmp(b))
        }
    }
    /// The enclosing table has joined both declarations to one source index.
    pub(super) fn same_owner_key(&mut self, a: &SymbolKey, b: &SymbolKey) -> Result<Ordering, E> {
        if self.metered() {
            same_owner_key(a, b, &mut |n| self.step(n))
        } else {
            Ok(a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)))
        }
    }
    pub(super) fn snapshot(&mut self, a: &SnapshotIndex, b: &SnapshotIndex) -> Result<Ordering, E> {
        if self.metered() {
            snapshot(a, b, &mut |n| self.step(n))
        } else {
            Ok((a.file, a.revision).cmp(&(b.file, b.revision)))
        }
    }
}

// Logical simultaneous helper frames. Index slices have the same header for
// every element type; the caller owns the callback's captured storage.
type SortWorkspace<'a> = (
    &'a mut [usize],        // sort slice
    &'a mut [usize],        // nested sift slice
    std::ops::Range<usize>, // active root/end loop
    [usize; 6],             // loop item, sift root/end, left/right/child
    [&'a (); 3],            // comparator and its work/key closure borrows
);
type KeyWorkspace<'a> = (
    [&'a SymbolKey; 4], // Work::key and key helper arguments
    [&'a ModuleIdentity; 2],
    [&'a str; 2],
    [&'a [u8]; 2],
    std::iter::Zip<std::slice::Iter<'a, String>, std::slice::Iter<'a, String>>,
    std::ops::Range<usize>,
    [std::cmp::Ordering; 3],
);
type QueryWorkspace<'a> = (
    &'a [SnapshotIndex],
    &'a SnapshotRef,
    [usize; 3], // start/end/middle
    [FileId; 2],
    [RevisionId; 2],
    std::cmp::Ordering,
);
type CallbackWorkspace<'a> = [&'a (); 8]; // nested work/charge bridges and field borrows

// Two Work owners, new limit headers, generic row/build returns beyond the
// established table, and conservative simultaneous sort/key/query frames.
pub(super) fn workspace<E>() -> usize {
    2 * size_of::<Work<'_, E>>()
        + size_of::<E>()
        + size_of::<Result<AdmittedRowOwnership, E>>()
            .saturating_sub(size_of::<AdmittedRowOwnership>())
        + size_of::<Result<(SourceOwnershipTable, usize), E>>()
            .saturating_sub(size_of::<SourceOwnershipTable>())
        + size_of::<[usize; 5]>()
        + size_of::<SortWorkspace<'_>>()
        + size_of::<KeyWorkspace<'_>>()
        + size_of::<QueryWorkspace<'_>>()
        + size_of::<CallbackWorkspace<'_>>()
        + size_of::<Result<Ordering, E>>()
        + size_of::<Result<Option<usize>, E>>()
}

// Prefix queries reuse the exact key/owner comparisons without a sorting owner.
// Account the byte loop and concrete error/result owners while callbacks unwind.
type PrefixByteWorkspace<'a> = ([&'a [u8]; 4], [usize; 4], [Ordering; 2]);
pub(super) fn query_workspace<E>() -> usize {
    size_of::<KeyWorkspace<'_>>()
        + size_of::<PrefixByteWorkspace<'_>>()
        + size_of::<CallbackWorkspace<'_>>()
        + size_of::<E>()
        + size_of::<Result<(), E>>()
        + size_of::<Result<Ordering, E>>()
}

pub(super) fn snapshot<E>(
    left: &SnapshotIndex,
    right: &SnapshotIndex,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Ordering, E> {
    charge(4)?;
    Ok((left.file, left.revision).cmp(&(right.file, right.revision)))
}

pub(super) fn representative<E>(
    values: &[SnapshotIndex],
    reference: &SnapshotRef,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Option<usize>, E> {
    let (mut start, mut end) = (0, values.len());
    while start < end {
        charge(5)?;
        let middle = start + (end - start) / 2;
        match (values[middle].file, values[middle].revision)
            .cmp(&(reference.file, reference.revision))
        {
            Ordering::Less => start = middle + 1,
            Ordering::Greater => end = middle,
            Ordering::Equal => return Ok(Some(middle)),
        }
    }
    Ok(None)
}

/// Admit each inspected pair before comparing it. Unequal prefixes never
/// inspect or charge the unused tail; equal prefixes retain ordinary byte order.
pub(super) fn bytes<E>(
    left: &[u8],
    right: &[u8],
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Ordering, E> {
    charge(1)?;
    for index in 0..left.len().min(right.len()) {
        charge(2)?;
        let order = left[index].cmp(&right[index]);
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    Ok(left.len().cmp(&right.len()))
}

fn text<E>(
    left: &str,
    right: &str,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Ordering, E> {
    bytes(left.as_bytes(), right.as_bytes(), charge)
}

pub(super) fn owner<E>(
    left: &ModuleIdentity,
    right: &ModuleIdentity,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Ordering, E> {
    charge(1)?;
    if std::mem::discriminant(left) != std::mem::discriminant(right) {
        // Derived Ord compares only discriminants when variants differ.
        return Ok(left.cmp(right));
    }
    match (left, right) {
        (ModuleIdentity::Project { domain: a }, ModuleIdentity::Project { domain: b }) => {
            text(a, b, charge)
        }
        (
            ModuleIdentity::Local {
                instance: a,
                domain: x,
            },
            ModuleIdentity::Local {
                instance: b,
                domain: y,
            },
        )
        | (
            ModuleIdentity::Published {
                instance: a,
                domain: x,
            },
            ModuleIdentity::Published {
                instance: b,
                domain: y,
            },
        )
        | (
            ModuleIdentity::Standard {
                bundle_digest: a,
                domain: x,
            },
            ModuleIdentity::Standard {
                bundle_digest: b,
                domain: y,
            },
        ) => {
            let order = text(a, b, charge)?;
            if order == Ordering::Equal {
                text(x, y, charge)
            } else {
                Ok(order)
            }
        }
        (ModuleIdentity::Standalone { domain: a }, ModuleIdentity::Standalone { domain: b }) => {
            charge(1)?;
            match (a, b) {
                (None, None) => Ok(Ordering::Equal),
                (None, Some(_)) => Ok(Ordering::Less),
                (Some(_), None) => Ok(Ordering::Greater),
                (Some(a), Some(b)) => text(a, b, charge),
            }
        }
        (
            ModuleIdentity::Core { catalog_digest: a },
            ModuleIdentity::Core { catalog_digest: b },
        ) => text(a, b, charge),
        _ => unreachable!("same admitted owner variant"),
    }
}

pub(super) fn key<E>(
    left: &SymbolKey,
    right: &SymbolKey,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Ordering, E> {
    let order = owner(&left.module, &right.module, charge)?;
    if order != Ordering::Equal {
        return Ok(order);
    }
    same_owner_key(left, right, charge)
}

fn same_owner_key<E>(
    left: &SymbolKey,
    right: &SymbolKey,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
) -> Result<Ordering, E> {
    charge(1)?;
    let order = left.kind.cmp(&right.kind);
    if order != Ordering::Equal {
        return Ok(order);
    }
    charge(1)?;
    for (left, right) in left.name.iter().zip(&right.name) {
        let order = text(left, right, charge)?;
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    Ok(left.name.len().cmp(&right.name.len()))
}

pub(super) fn sort<T, E>(
    values: &mut [T],
    mut compare: impl FnMut(&T, &T) -> Result<Ordering, E>,
) -> Result<(), E> {
    fn sift<T, E>(
        values: &mut [T],
        mut root: usize,
        end: usize,
        compare: &mut impl FnMut(&T, &T) -> Result<Ordering, E>,
    ) -> Result<(), E> {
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
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_comparison_counts_only_the_inspected_prefix_and_refuses_before_the_next_pair() {
        let left: &[u8] = b"abcx-unused-left-tail";
        let right: &[u8] = b"abcy-unused-right-tail";
        let mut used = 0usize;
        assert_eq!(
            bytes(left, right, &mut |count| {
                used += count;
                Ok::<(), usize>(())
            })
            .unwrap(),
            left.cmp(right)
        );
        assert_eq!(used, 9);
        for maximum in [9, 8] {
            let mut used = 0usize;
            let result = bytes(left, right, &mut |count| {
                used += count;
                if used > maximum {
                    Err(used)
                } else {
                    Ok::<(), usize>(())
                }
            });
            assert_eq!(result.is_ok(), maximum == 9);
            assert_eq!(used, 9);
            if maximum == 8 {
                assert_eq!(result.unwrap_err(), 9);
            }
        }
        for (left, right) in [
            ("", ""),
            ("", "é"),
            ("ab", "abc"),
            ("café", "café"),
            ("café", "cafe"),
            ("é", "ê"),
        ] {
            assert_eq!(
                bytes(left.as_bytes(), right.as_bytes(), &mut |_| Ok::<(), usize>(
                    ()
                ))
                .unwrap(),
                left.cmp(right)
            );
        }
    }

    #[test]
    fn all_owner_kind_and_path_orders_match_the_derived_canonical_key_order() {
        let owners = [
            ModuleIdentity::Project {
                domain: "Library".into(),
            },
            ModuleIdentity::Project {
                domain: "Library.É".into(),
            },
            ModuleIdentity::Local {
                instance: "a".repeat(64),
                domain: "Library".into(),
            },
            ModuleIdentity::Local {
                instance: "b".repeat(64),
                domain: "Library".into(),
            },
            ModuleIdentity::Local {
                instance: "a".repeat(64),
                domain: "Library.É".into(),
            },
            ModuleIdentity::Published {
                instance: "a".repeat(64),
                domain: "Library".into(),
            },
            ModuleIdentity::Standalone { domain: None },
            ModuleIdentity::Standalone {
                domain: Some("Library".into()),
            },
            ModuleIdentity::Standalone {
                domain: Some("Library.É".into()),
            },
            ModuleIdentity::Core {
                catalog_digest: "a".repeat(64),
            },
            ModuleIdentity::Core {
                catalog_digest: "b".repeat(64),
            },
            ModuleIdentity::Standard {
                bundle_digest: "a".repeat(64),
                domain: "Rava.String".into(),
            },
            ModuleIdentity::Standard {
                bundle_digest: "a".repeat(64),
                domain: "Rava.Arguments".into(),
            },
            ModuleIdentity::Standard {
                bundle_digest: "b".repeat(64),
                domain: "Rava.String".into(),
            },
        ];
        let kinds = [
            SymbolKind::Function,
            SymbolKind::Record,
            SymbolKind::Variant,
            SymbolKind::Alias,
            SymbolKind::Noun,
            SymbolKind::Members,
            SymbolKind::Rule,
            SymbolKind::Constant,
            SymbolKind::Field,
            SymbolKind::Case,
            SymbolKind::Builtin,
        ];
        let names: Vec<Vec<String>> = vec![
            vec![],
            vec!["café".into()],
            vec!["cafe".into()],
            vec!["café".into(), "field name".into()],
        ];
        for left in &owners {
            for right in &owners {
                assert_eq!(
                    owner(left, right, &mut |_| Ok::<(), usize>(())).unwrap(),
                    left.cmp(right)
                );
            }
        }
        let mut keys = Vec::new();
        for kind in kinds {
            for name in &names {
                keys.push(SymbolKey {
                    module: owners[2].clone(),
                    kind,
                    name: name.clone(),
                });
            }
        }
        for left in &keys {
            for right in &keys {
                assert_eq!(
                    key(left, right, &mut |_| Ok::<(), usize>(())).unwrap(),
                    left.cmp(right)
                );
            }
        }
        let left = SymbolKey {
            module: owners[2].clone(),
            kind: SymbolKind::Field,
            name: vec!["unused".repeat(100)],
        };
        let right = SymbolKey {
            module: owners[3].clone(),
            kind: SymbolKind::Builtin,
            name: vec!["another unused".repeat(100)],
        };
        let mut used = 0;
        assert_eq!(
            key(&left, &right, &mut |count| {
                used += count;
                Ok::<(), usize>(())
            })
            .unwrap(),
            left.cmp(&right)
        );
        assert_eq!(used, 4);
    }
}
