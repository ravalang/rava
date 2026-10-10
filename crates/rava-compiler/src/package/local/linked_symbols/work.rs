//! Allocation-free name ordering shares the caller's retained work cursor.
use super::*;
use std::cmp::Ordering;

pub(super) fn key_bytes(key: &SymbolKey) -> usize {
    owner_bytes(&key.module).saturating_add(key_suffix_bytes(key))
}

pub(super) fn owner_bytes(owner: &ModuleIdentity) -> usize {
    match owner {
        ModuleIdentity::Project { domain } => domain.len(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.len() + domain.len(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.len() + domain.len(),
    }
}

pub(super) fn key_suffix_bytes(key: &SymbolKey) -> usize {
    key.name.iter().fold(64usize, |bytes, name| {
        bytes.saturating_add(canonical_string_bytes(name))
    })
}

pub(super) fn key_string_excess(key: &SymbolKey) -> usize {
    let excess = |value: &String| value.capacity().saturating_sub(value.len());
    let owner = match &key.module {
        ModuleIdentity::Project { domain } => excess(domain),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, excess),
        ModuleIdentity::Core { catalog_digest } => excess(catalog_digest),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => excess(bundle_digest) + excess(domain),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => excess(instance) + excess(domain),
    };
    key.name
        .iter()
        .fold(owner, |bytes, name| bytes.saturating_add(excess(name)))
}

/// Admit each inspected pair before comparing it. Unequal prefixes never
/// inspect or charge the unused tail; equal prefixes retain ordinary byte order.
pub(super) fn bytes(
    left: &[u8],
    right: &[u8],
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    charge(3)?;
    if std::ptr::eq(left, right) {
        return Ok(Ordering::Equal);
    }
    for index in 0..left.len().min(right.len()) {
        charge(2)?;
        let order = left[index].cmp(&right[index]);
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    Ok(left.len().cmp(&right.len()))
}

fn text(
    left: &str,
    right: &str,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    bytes(left.as_bytes(), right.as_bytes(), charge)
}

pub(super) fn owner(
    left: &ModuleIdentity,
    right: &ModuleIdentity,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    charge(2)?;
    if std::ptr::eq(left, right) {
        return Ok(Ordering::Equal);
    }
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

pub(super) fn key(
    left: &SymbolKey,
    right: &SymbolKey,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    charge(2)?;
    if std::ptr::eq(left, right) {
        return Ok(Ordering::Equal);
    }
    let order = owner(&left.module, &right.module, charge)?;
    if order != Ordering::Equal {
        return Ok(order);
    }
    charge(1)?;
    let order = left.kind.cmp(&right.kind);
    if order != Ordering::Equal {
        return Ok(order);
    }
    names(&left.name, &right.name, charge)
}

pub(super) fn names(
    left: &[String],
    right: &[String],
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    charge(1)?;
    for (left, right) in left.iter().zip(right) {
        let order = text(left, right, charge)?;
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    Ok(left.len().cmp(&right.len()))
}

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

/// Fallible heap sort meters control, comparisons and each complete value swap.
pub(super) fn sort_admitted<T, C: FnMut(usize) -> Result<(), Diagnostic>>(
    values: &mut [T],
    charge: &mut C,
    mut compare: impl FnMut(&T, &T, &mut C) -> Result<Ordering, Diagnostic>,
) -> Result<(), Diagnostic> {
    fn swap<T, C: FnMut(usize) -> Result<(), Diagnostic>>(
        values: &mut [T],
        a: usize,
        b: usize,
        charge: &mut C,
    ) -> Result<(), Diagnostic> {
        charge(3 * size_of::<T>().div_ceil(size_of::<usize>()) + 1)?;
        values.swap(a, b);
        Ok(())
    }
    fn sift<T, C: FnMut(usize) -> Result<(), Diagnostic>>(
        values: &mut [T],
        mut root: usize,
        end: usize,
        charge: &mut C,
        compare: &mut impl FnMut(&T, &T, &mut C) -> Result<Ordering, Diagnostic>,
    ) -> Result<(), Diagnostic> {
        loop {
            charge(5)?;
            let left = root.saturating_mul(2).saturating_add(1);
            if left >= end {
                return Ok(());
            }
            let right = left + 1;
            let child = if right < end
                && compare(&values[left], &values[right], charge)? == Ordering::Less
            {
                right
            } else {
                left
            };
            if compare(&values[root], &values[child], charge)? != Ordering::Less {
                return Ok(());
            }
            swap(values, root, child, charge)?;
            root = child;
        }
    }
    charge(2)?;
    for root in (0..values.len() / 2).rev() {
        charge(1)?;
        sift(values, root, values.len(), charge, &mut compare)?;
    }
    for end in (1..values.len()).rev() {
        charge(1)?;
        swap(values, 0, end, charge)?;
        sift(values, 0, end, charge, &mut compare)?;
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
                Ok(())
            })
            .unwrap(),
            left.cmp(right)
        );
        assert_eq!(used, 11);
        for maximum in [11, 10] {
            let mut used = 0usize;
            let result = bytes(left, right, &mut |count| {
                used += count;
                if used > maximum {
                    Err(crate::package::diagnostics::limit(
                        "prepared import work",
                        maximum as u64,
                        used as u64,
                        None,
                    ))
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.is_ok(), maximum == 11);
            assert_eq!(used, 11);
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
                bytes(left.as_bytes(), right.as_bytes(), &mut |_| Ok(())).unwrap(),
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
                    owner(left, right, &mut |_| Ok(())).unwrap(),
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
                assert_eq!(key(left, right, &mut |_| Ok(())).unwrap(), left.cmp(right));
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
                Ok(())
            })
            .unwrap(),
            left.cmp(&right)
        );
        assert_eq!(used, 9);
    }
}
