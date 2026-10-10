//! Canonical declaration keys and reversible internal linker spellings.
use super::{
    identity::{Record, Writer, canonical, copy_string, invalid, vector},
    inputs::{LocalMetadataBudget, canonical_string_bytes},
};
use rava_source::{
    Diagnostic, Span,
    canonical::Error,
    identity::{ModuleIdentity, SymbolKey, SymbolKind},
};
use std::mem::size_of;
mod admitted;
mod query;
mod work;

/// Linker names are private to lowered syntax. Every consumer keeps the key.
#[derive(Debug)]
pub(crate) struct LinkedSymbols {
    rows: Vec<LinkedSymbol>,
    by_spelling: Vec<usize>,
    by_module: Vec<std::ops::Range<usize>>,
    metadata_bytes: usize,
}
#[derive(Debug)]
struct LinkedSymbol {
    key: SymbolKey,
    canonical: Vec<u8>,
    spelling: String,
    display: String,
}
struct ModuleRecord<'a>(&'a ModuleIdentity);
impl Record for ModuleRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self.0 {
            ModuleIdentity::Project { domain } => {
                writer.object(&[("domain", domain), ("origin", &"project")])
            }
            ModuleIdentity::Standalone { domain } => {
                writer.object(&[("domain", domain), ("origin", &"standalone")])
            }
            ModuleIdentity::Core { catalog_digest } => {
                writer.object(&[("catalog_digest", catalog_digest), ("origin", &"core")])
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => writer.object(&[
                ("bundle_digest", bundle_digest),
                ("domain", domain),
                ("origin", &"standard"),
            ]),
            ModuleIdentity::Local { instance, domain } => writer.object(&[
                ("domain", domain),
                ("instance", instance),
                ("origin", &"local"),
            ]),
            ModuleIdentity::Published { instance, domain } => writer.object(&[
                ("domain", domain),
                ("instance", instance),
                ("origin", &"published"),
            ]),
        }
    }
}
struct KeyRecord<'a>(&'a SymbolKey);
fn kind_name(kind: SymbolKind) -> &'static str {
    match kind {
        SymbolKind::Function => "function",
        SymbolKind::Record => "record",
        SymbolKind::Variant => "variant",
        SymbolKind::Alias => "alias",
        SymbolKind::Noun => "noun",
        SymbolKind::Members => "members",
        SymbolKind::Rule => "rule",
        SymbolKind::Constant => "constant",
        SymbolKind::Field => "field",
        SymbolKind::Case => "case",
        SymbolKind::Builtin => "builtin",
    }
}
impl Record for KeyRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        let kind = kind_name(self.0.kind);
        writer.object(&[
            ("kind", &kind),
            ("module", &ModuleRecord(&self.0.module)),
            ("name", &self.0.name),
        ])
    }
}

/// Copy a checked owner after admitting each owned string in the shared ledger.
pub(super) fn copy_owner(
    module: &ModuleIdentity,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<ModuleIdentity, Diagnostic> {
    Ok(match module {
        ModuleIdentity::Project { domain } => ModuleIdentity::Project {
            domain: copy_string(domain, budget, at)?,
        },
        ModuleIdentity::Standalone { domain } => ModuleIdentity::Standalone {
            domain: domain
                .as_ref()
                .map(|d| copy_string(d, budget, at))
                .transpose()?,
        },
        ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
            catalog_digest: copy_string(catalog_digest, budget, at)?,
        },
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => ModuleIdentity::Standard {
            bundle_digest: copy_string(bundle_digest, budget, at)?,
            domain: copy_string(domain, budget, at)?,
        },
        ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
            instance: copy_string(instance, budget, at)?,
            domain: copy_string(domain, budget, at)?,
        },
        ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
            instance: copy_string(instance, budget, at)?,
            domain: copy_string(domain, budget, at)?,
        },
    })
}
fn copy_key(
    key: &SymbolKey,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<SymbolKey, Diagnostic> {
    key.field_bytes(budget.remaining())
        .map_err(|_| invalid("The declaration needs a valid bounded canonical key.", at))?;
    let module = copy_owner(&key.module, budget, at)?;
    let mut name = vector(key.name.len(), budget, at)?;
    for part in &key.name {
        name.push(copy_string(part, budget, at)?);
    }
    Ok(SymbolKey {
        module,
        kind: key.kind,
        name,
    })
}
fn display_name(
    key: &SymbolKey,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<String, Diagnostic> {
    let domain = match &key.module {
        ModuleIdentity::Project { domain }
        | ModuleIdentity::Local { domain, .. }
        | ModuleIdentity::Published { domain, .. }
        | ModuleIdentity::Standard { domain, .. } => Some(domain.as_str()),
        ModuleIdentity::Standalone { domain } => domain.as_deref(),
        ModuleIdentity::Core { .. } => Some("Core"),
    };
    let pieces = domain
        .into_iter()
        .chain(key.name.iter().map(String::as_str));
    let count = pieces.clone().count();
    let bytes = pieces
        .clone()
        .fold(count.saturating_sub(1), |n, p| n.saturating_add(p.len()));
    let charge = pieces.clone().fold(2 + count.saturating_sub(1), |n, p| {
        n.saturating_add(canonical_string_bytes(p).saturating_sub(2))
    });
    budget.reserve(charge, at)?;
    let mut result = String::new();
    result.try_reserve_exact(bytes).map_err(|_| {
        invalid(
            "The host could not reserve a readable declaration name.",
            at,
        )
    })?;
    for piece in pieces {
        if !result.is_empty() {
            result.push('.');
        }
        result.push_str(piece);
    }
    budget.reserve(result.capacity().saturating_sub(bytes), at)?;
    Ok(result)
}
impl LinkedSymbols {
    pub(super) fn new<'a>(
        keys: impl ExactSizeIterator<Item = &'a SymbolKey>,
        budget: &mut LocalMetadataBudget,
        at: Option<Span>,
    ) -> Result<Self, Diagnostic> {
        Self::new_with_work(keys, budget, at, &mut |_| Ok(()))
    }
    /// One borrowed original-key inventory supplies names without another source collection.
    #[cfg(test)]
    pub(crate) fn from_keys_with_work<'a>(
        keys: impl ExactSizeIterator<Item = &'a SymbolKey>,
        retained: usize,
        at: Option<Span>,
        mut charge: impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let mut budget = LocalMetadataBudget::from_retained(retained, at)?;
        Self::new_with_work(keys, &mut budget, at, &mut charge)
    }
    fn new_with_work<'a>(
        keys: impl ExactSizeIterator<Item = &'a SymbolKey>,
        budget: &mut LocalMetadataBudget,
        at: Option<Span>,
        charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<Self, Diagnostic> {
        let starting_bytes = budget.used();
        // The resolver retains this table in an Arc, including its counters.
        budget.reserve(size_of::<Self>() + 2 * size_of::<usize>(), at)?;
        let mut rows = vector::<LinkedSymbol>(keys.len(), budget, at)?;
        for key in keys {
            // Validation, copies, both canonical writer passes and display
            // construction inspect at most this conservative byte allowance.
            charge(work::key_bytes(key).saturating_mul(12).saturating_add(128))?;
            let key = copy_key(key, budget, at)?;
            budget.reserve(work::key_string_excess(&key), at)?;
            let canonical = canonical(&KeyRecord(&key), budget, at)?;
            let display = display_name(&key, budget, at)?;
            rows.push(LinkedSymbol {
                key,
                canonical,
                spelling: String::new(),
                display,
            });
        }
        work::sort(&mut rows, |a, b| {
            work::bytes(&a.canonical, &b.canonical, charge)
        })?;
        for pair in rows.windows(2) {
            if work::bytes(&pair[0].canonical, &pair[1].canonical, charge)?
                == std::cmp::Ordering::Equal
            {
                return Err(invalid(
                    "Each linked declaration needs one canonical key.",
                    at,
                ));
            }
        }
        for (ordinal, row) in rows.iter_mut().enumerate() {
            charge(32)?;
            // Sixteen decimal digits cover every declaration admitted by the ledger.
            let mut bytes = [b'0'; 16];
            let mut value = ordinal;
            for byte in bytes.iter_mut().rev() {
                *byte += (value % 10) as u8;
                value /= 10;
            }
            if value != 0 {
                return Err(invalid(
                    "The linked declaration ordinal exceeds its admitted bound.",
                    at,
                ));
            }
            let digits = std::str::from_utf8(&bytes).expect("decimal ASCII");
            let prefix = "$rava_link$";
            budget.reserve(2 + prefix.len() + digits.len(), at)?;
            let mut spelling = String::new();
            spelling
                .try_reserve_exact(prefix.len() + digits.len())
                .map_err(|_| {
                    invalid(
                        "The host could not reserve an internal declaration name.",
                        at,
                    )
                })?;
            spelling.push_str(prefix);
            spelling.push_str(digits);
            budget.reserve(
                spelling
                    .capacity()
                    .saturating_sub(prefix.len() + digits.len()),
                at,
            )?;
            row.spelling = spelling;
        }
        // Lookup does not need to encode or allocate a temporary canonical key.
        work::sort(&mut rows, |a, b| work::key(&a.key, &b.key, charge))?;
        let mut by_spelling = vector(rows.len(), budget, at)?;
        charge(rows.len())?;
        by_spelling.extend(0..rows.len());
        work::sort(&mut by_spelling, |&a, &b| {
            work::bytes(
                rows[a].spelling.as_bytes(),
                rows[b].spelling.as_bytes(),
                charge,
            )
        })?;
        let mut by_module: Vec<std::ops::Range<usize>> = vector(rows.len(), budget, at)?;
        for (index, row) in rows.iter().enumerate() {
            charge(4)?;
            let same = match by_module.last() {
                Some(range) => {
                    work::owner(&rows[range.start].key.module, &row.key.module, charge)?
                        == std::cmp::Ordering::Equal
                }
                None => false,
            };
            charge(3)?;
            if same {
                by_module.last_mut().expect("existing module").end = index + 1;
            } else {
                by_module.push(index..index + 1);
            }
        }
        let metadata_bytes = budget.used() - starting_bytes;
        Ok(Self {
            rows,
            by_spelling,
            by_module,
            metadata_bytes,
        })
    }
    pub(crate) fn from_sources(
        sources: &Vec<rava_core::source_ownership::SourceOwnership>,
        retained: usize,
        at: Option<Span>,
    ) -> Result<Self, Diagnostic> {
        let mut budget = LocalMetadataBudget::from_retained(retained, at)?;
        budget.reserve(crate::source_ownership::retained_bytes(sources)?, at)?;
        let count = sources.iter().try_fold(0usize, |count, source| {
            count
                .checked_add(source.declarations.len())
                .ok_or_else(|| invalid("The declaration inventory exceeds the package limit.", at))
        })?;
        let mut keys = vector(count, &mut budget, at)?;
        keys.extend(
            sources
                .iter()
                .flat_map(|s| s.declarations.iter().map(|d| &d.key)),
        );
        Self::new(keys.into_iter(), &mut budget, at)
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn entry_count(&self) -> usize {
        self.rows.len()
    }
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, &SymbolKey)> {
        self.rows
            .iter()
            .map(|row| (row.spelling.as_str(), &row.key))
    }
    pub(crate) fn spelling_for(
        &self,
        module: &ModuleIdentity,
        kind: SymbolKind,
        name: &str,
    ) -> Option<&str> {
        self.rows
            .binary_search_by(|row| {
                row.key
                    .module
                    .cmp(module)
                    .then(row.key.kind.cmp(&kind))
                    .then_with(|| {
                        row.key
                            .name
                            .iter()
                            .map(String::as_str)
                            .cmp(std::iter::once(name))
                    })
            })
            .ok()
            .map(|i| self.rows[i].spelling.as_str())
    }
    pub(crate) fn spelling(&self, key: &SymbolKey) -> Option<&str> {
        self.rows
            .binary_search_by(|row| row.key.cmp(key))
            .ok()
            .map(|i| self.rows[i].spelling.as_str())
    }
    pub(crate) fn key(&self, spelling: &str) -> Option<&SymbolKey> {
        self.by_spelling
            .binary_search_by(|&i| self.rows[i].spelling.as_str().cmp(spelling))
            .ok()
            .map(|i| &self.rows[self.by_spelling[i]].key)
    }
    pub(crate) fn canonical(&self, spelling: &str) -> Option<&[u8]> {
        self.by_spelling
            .binary_search_by(|&i| self.rows[i].spelling.as_str().cmp(spelling))
            .ok()
            .map(|i| self.rows[self.by_spelling[i]].canonical.as_slice())
    }
    pub(crate) fn display(&self, key: &SymbolKey) -> Option<&str> {
        self.rows
            .binary_search_by(|row| row.key.cmp(key))
            .ok()
            .map(|i| self.rows[i].display.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(instance: char, name: &str) -> SymbolKey {
        SymbolKey {
            module: ModuleIdentity::Local {
                instance: instance.to_string().repeat(64),
                domain: "Library".into(),
            },
            kind: SymbolKind::Function,
            name: vec![name.into()],
        }
    }
    #[test]
    fn identity_and_ordinals_survive_input_order_and_equal_display_names() {
        let a = key('a', "answer");
        let b = key('b', "answer");
        let keys = [a.clone(), b.clone()];
        let first = LinkedSymbols::new(keys.iter(), &mut LocalMetadataBudget::new(), None).unwrap();
        let reversed = [b.clone(), a.clone()];
        let second =
            LinkedSymbols::new(reversed.iter(), &mut LocalMetadataBudget::new(), None).unwrap();
        assert_ne!(first.spelling(&a), first.spelling(&b));
        for key in [&a, &b] {
            assert_eq!(first.spelling(key), second.spelling(key));
            assert_eq!(first.key(first.spelling(key).unwrap()), Some(key));
            assert_eq!(
                first.canonical(first.spelling(key).unwrap()),
                second.canonical(second.spelling(key).unwrap())
            );
            assert_eq!(first.display(key), Some("Library.answer"));
        }
        assert_eq!(first.key("$rava_link$9999999999999999"), None);
    }
    #[test]
    fn duplicate_keys_and_one_byte_short_budget_reject() {
        let keys = [key('a', "café")];
        let mut budget = LocalMetadataBudget::new();
        LinkedSymbols::new(keys.iter(), &mut budget, None).unwrap();
        let charge = budget.used();
        let max = crate::package::external::MAX_METADATA_BYTES;
        let mut exact = LocalMetadataBudget::from_retained(max - charge, None).unwrap();
        LinkedSymbols::new(keys.iter(), &mut exact, None).unwrap();
        assert_eq!(exact.used(), max);
        let mut short = LocalMetadataBudget::from_retained(max - charge + 1, None).unwrap();
        assert!(LinkedSymbols::new(keys.iter(), &mut short, None).is_err());
        let repeated = [keys[0].clone(), keys[0].clone()];
        assert!(
            LinkedSymbols::new(repeated.iter(), &mut LocalMetadataBudget::new(), None).is_err()
        );
    }
    #[test]
    fn canonical_keys_match_shared_json() {
        let key = key('a', "café");
        let actual = canonical(&KeyRecord(&key), &mut LocalMetadataBudget::new(), None).unwrap();
        let expected =
            rava_source::canonical::encode(&serde_json::to_value(&key).unwrap(), 8192).unwrap();
        assert_eq!(actual, expected);
    }
    #[test]
    fn charged_keys_keep_canonical_names_and_exact_storage_work_boundaries() {
        let keys = [key('b', "café"), key('a', "café"), key('a', "field name")];
        let existing =
            LinkedSymbols::new(keys.iter(), &mut LocalMetadataBudget::new(), None).unwrap();
        let mut performed = 0usize;
        let charged = LinkedSymbols::from_keys_with_work(keys.iter(), 4096, None, |count| {
            performed += count;
            Ok(())
        })
        .unwrap();
        assert!(performed > 0);
        assert_eq!(charged.metadata_bytes(), existing.metadata_bytes());
        let mut canonical_order: Vec<_> = keys
            .iter()
            .map(|key| {
                (
                    rava_source::canonical::encode(&serde_json::to_value(key).unwrap(), 8192)
                        .unwrap(),
                    key,
                )
            })
            .collect();
        canonical_order.sort_by(|a, b| a.0.cmp(&b.0));
        for (ordinal, (bytes, key)) in canonical_order.iter().enumerate() {
            let spelling = format!("$rava_link${ordinal:016}");
            assert_eq!(charged.spelling(key), Some(spelling.as_str()));
            assert_eq!(charged.canonical(&spelling), Some(bytes.as_slice()));
        }
        for key in &keys {
            let name = existing.spelling(key).unwrap();
            assert_eq!(charged.spelling(key), Some(name));
            assert_eq!(charged.key(name), Some(key));
            assert_eq!(charged.canonical(name), existing.canonical(name));
            assert_eq!(charged.display(key), existing.display(key));
        }
        let charge = charged.metadata_bytes();
        let maximum = crate::package::external::MAX_METADATA_BYTES;
        drop(charged);
        for _ in 0..2 {
            let exact =
                LinkedSymbols::from_keys_with_work(keys.iter(), maximum - charge, None, |_| Ok(()))
                    .unwrap();
            assert_eq!(exact.metadata_bytes(), charge);
            drop(exact);
            assert_eq!(
                LinkedSymbols::from_keys_with_work(
                    keys.iter(),
                    maximum - charge + 1,
                    None,
                    |_| Ok(())
                )
                .unwrap_err()
                .code,
                "E_LIMIT"
            );
        }
        let mut seen = 0usize;
        let error = LinkedSymbols::from_keys_with_work(keys.iter(), 4096, None, |count| {
            seen = seen.saturating_add(count);
            if seen > performed - 1 {
                Err(crate::package::diagnostics::limit(
                    "prepared import work",
                    (performed - 1) as u64,
                    seen as u64,
                    None,
                ))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(seen, performed);
        assert_eq!(keys[0].name, ["café"]);
        let duplicate = [&keys[0], &keys[0]];
        assert!(
            LinkedSymbols::from_keys_with_work(duplicate.into_iter(), 4096, None, |_| Ok(()))
                .is_err()
        );
    }
}
