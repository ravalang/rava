//! Exact canonical owner bytes support row construction and comparisons.
use super::*;
use crate::package::local::identity::storage;
use std::{cmp::Ordering, mem::size_of_val};
mod ledger;
mod owners;
mod sort;
use ledger::Ledger;
use owners::Owners;

// Only Owners::intern produces these bytes, through the unchanged ModuleRecord
// writer after complete owner equality. Reuse its object inside each key.
struct EncodedModule<'a>(&'a [u8]);
impl Record for EncodedModule<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.bytes(self.0)
    }
}
struct CachedKeyRecord<'a> {
    key: &'a SymbolKey,
    module: EncodedModule<'a>,
}
impl Record for CachedKeyRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        let kind = kind_name(self.key.kind);
        writer.object(&[
            ("kind", &kind),
            ("module", &self.module),
            ("name", &self.key.name),
        ])
    }
}

#[derive(Debug)]
pub(crate) struct AdmittedLinkedSymbols {
    symbols: LinkedSymbols,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl AdmittedLinkedSymbols {
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    pub(crate) fn into_symbols(self) -> LinkedSymbols {
        self.symbols
    }
}
struct Candidate {
    row: LinkedSymbol,
    owner: usize,
    name_offset: usize,
    canonical_ordinal: usize,
}

// Temporary Vec headers/backing are admitted by Ledger::vector. These named
// frames cover simultaneous copied values, writer/sort/query borrows, scalar
// cursors and actual Diagnostic/Result owners in the nested helpers.
type CopyFrame = (SymbolKey, LinkedSymbol, Candidate, String, Vec<u8>);
type WriterFrame<'a> = (
    [Writer<'a>; 2],
    [[(&'a str, &'a dyn Record); 3]; 2],
    std::str::Chars<'a>,
    [u16; 2],
    [u8; 6],
    [usize; 3],
);
type CachedOwnerFrame<'a> = (
    &'a owners::OwnerRecord<'a>,
    CachedKeyRecord<'a>,
    &'a [u8],
    Result<&'a [u8], Diagnostic>,
);
type SortFrame<'a> = (
    [&'a (); 8],
    [&'a [usize]; 2],
    &'a mut [Candidate],
    std::ops::Range<usize>,
    [usize; 8],
    [Ordering; 3],
);
type OrdinalFrame = ([u8; 16], String, [usize; 3]);
const WORKSPACE: usize = size_of::<Ledger>()
    + size_of::<CopyFrame>()
    + size_of::<WriterFrame<'static>>()
    + size_of::<CachedOwnerFrame<'static>>()
    + size_of::<SortFrame<'static>>()
    + size_of::<OrdinalFrame>()
    + size_of::<Option<usize>>()
    + size_of::<std::ops::Range<usize>>()
    + query::WORKSPACE
    + size_of::<Diagnostic>()
    + size_of::<Result<AdmittedLinkedSymbols, Diagnostic>>()
        .saturating_sub(size_of::<AdmittedLinkedSymbols>())
    + size_of::<Result<LinkedSymbol, Diagnostic>>()
    + size_of::<Result<SymbolKey, Diagnostic>>()
    + size_of::<Result<Vec<u8>, Diagnostic>>()
    + size_of::<Result<String, Diagnostic>>();

impl LinkedSymbols {
    pub(crate) fn admit_keys_with_work<'a>(
        keys: impl ExactSizeIterator<Item = &'a SymbolKey>,
        retained: usize,
        at: Option<Span>,
        mut charge: impl FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<AdmittedLinkedSymbols, Diagnostic> {
        let mut ledger = Ledger::new(retained, at)?;
        let workspace = WORKSPACE
            .saturating_add(size_of_val(&keys))
            .saturating_add(size_of_val(&charge));
        ledger.reserve(
            workspace
                .saturating_add(size_of::<AdmittedLinkedSymbols>())
                .saturating_add(size_of::<Self>() + 2 * size_of::<usize>()),
        )?;
        charge(1)?;
        let count = keys.len();
        let mut candidates = ledger.vector::<Candidate>(count)?;
        let mut owners = Owners::new(count, &mut ledger)?;
        for original in keys {
            charge(2)?;
            if candidates.len() == count {
                return Err(cardinality(at));
            }
            charge(original.name.len().saturating_add(4))?;
            // Computing the encoded allowance walks the original UTF-8 names.
            // Their scalar lengths are admitted above; admit every raw byte
            // before canonical_string_bytes inspects those characters.
            let name_bytes = original
                .name
                .iter()
                .fold(0usize, |bytes, name| bytes.saturating_add(name.len()));
            charge(name_bytes)?;
            charge(
                work::key_suffix_bytes(original)
                    .saturating_mul(12)
                    // Validation, copied-string admission/copy and readable
                    // domain construction still visit the complete raw owner.
                    .saturating_add(work::owner_bytes(&original.module).saturating_mul(6))
                    .saturating_add(128),
            )?;
            let key = copy_key(original, &mut ledger.budget, at)?;
            ledger.observe();
            ledger.reserve(work::key_string_excess(&key))?;
            let owner = owners.intern(&original.module, &mut ledger, &mut charge)?;
            let canonical = cached_key(&key, &owners.records[owner], &mut ledger, &mut charge)?;
            ledger.observe();
            let display = display_name(&key, &mut ledger.budget, at)?;
            ledger.observe();
            charge(5)?;
            let module_length = owners.records[owner]
                .canonical
                .len()
                .checked_sub(1)
                .ok_or_else(|| cardinality(at))?;
            let name_offset = b"{\"kind\":".len()
                + 2
                + kind_name(key.kind).len()
                + b",\"module\":".len()
                + module_length
                + b",\"name\":".len();
            if name_offset >= canonical.len() {
                return Err(invalid("The linked key needs its exact writer prefix.", at));
            }
            candidates.push(Candidate {
                row: LinkedSymbol {
                    key,
                    canonical,
                    spelling: String::new(),
                    display,
                },
                owner,
                name_offset,
                canonical_ordinal: usize::MAX,
            });
        }
        charge(1)?;
        if candidates.len() != count {
            return Err(cardinality(at));
        }
        owners.rank(&mut ledger, &mut charge)?;
        sort::sort(&mut candidates, &mut charge, |a, b, charge| {
            canonical_order(a, b, &owners, charge)
        })?;
        for pair in candidates.windows(2) {
            charge(2)?;
            if canonical_order(&pair[0], &pair[1], &owners, &mut charge)? == Ordering::Equal {
                return Err(invalid(
                    "Each linked declaration needs one canonical key.",
                    at,
                ));
            }
        }
        for (ordinal, candidate) in candidates.iter_mut().enumerate() {
            candidate.row.spelling = spelling(ordinal, &mut ledger, &mut charge)?;
            charge(1)?;
            candidate.canonical_ordinal = ordinal;
        }
        sort::sort(&mut candidates, &mut charge, |a, b, charge| {
            charge(3)?;
            let order = owners.records[a.owner]
                .derived_rank
                .cmp(&owners.records[b.owner].derived_rank);
            if order != Ordering::Equal {
                return Ok(order);
            }
            charge(1)?;
            let order = a.row.key.kind.cmp(&b.row.key.kind);
            if order != Ordering::Equal {
                return Ok(order);
            }
            work::names(&a.row.key.name, &b.row.key.name, charge)
        })?;
        let mut rows = ledger.vector(count)?;
        let mut by_spelling = ledger.vector(count)?;
        let mut by_module: Vec<std::ops::Range<usize>> = ledger.vector(owners.records.len())?;
        let mut previous_owner = None;
        charge(count)?;
        by_spelling.resize(count, usize::MAX);
        let candidate_bytes = storage::<Candidate>(candidates.capacity());
        for (position, candidate) in candidates.drain(..).enumerate() {
            charge(5)?;
            let ordinal = candidate.canonical_ordinal;
            if ordinal >= count || by_spelling[ordinal] != usize::MAX {
                return Err(invalid(
                    "The linked ordinals need one complete reverse index.",
                    at,
                ));
            }
            charge(5)?;
            if previous_owner == Some(candidate.owner) {
                by_module.last_mut().expect("existing admitted owner").end = position + 1;
            } else {
                by_module.push(position..position + 1);
                previous_owner = Some(candidate.owner);
            }
            by_spelling[ordinal] = position;
            rows.push(candidate.row);
        }
        drop(candidates);
        ledger.release(candidate_bytes);
        let owner_bytes = owners.retained_bytes(&mut charge)?;
        drop(owners);
        ledger.release(owner_bytes);
        ledger.release(workspace);
        let metadata_bytes = ledger.retained();
        let symbols = Self {
            rows,
            by_spelling,
            by_module,
            metadata_bytes: metadata_bytes - size_of::<AdmittedLinkedSymbols>(),
        };
        Ok(AdmittedLinkedSymbols {
            symbols,
            metadata_bytes,
            peak_metadata_bytes: ledger.peak(),
        })
    }
}

fn cached_key(
    key: &SymbolKey,
    owner: &owners::OwnerRecord<'_>,
    ledger: &mut Ledger,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Vec<u8>, Diagnostic> {
    charge(3)?;
    let module = owner.canonical.strip_suffix(b"\n").ok_or_else(|| {
        invalid(
            "The linked owner needs its complete canonical record.",
            ledger.at,
        )
    })?;
    // The counting pass reads only this immutable slice's length. The output
    // pass copies its complete admitted bytes once, without re-encoding fields.
    charge(module.len().saturating_add(8))?;
    canonical(
        &CachedKeyRecord {
            key,
            module: EncodedModule(module),
        },
        &mut ledger.budget,
        ledger.at,
    )
}

fn cardinality(at: Option<Span>) -> Diagnostic {
    invalid(
        "The linked inventory needs exactly its declared key cardinality.",
        at,
    )
}
fn kind_rank(kind: SymbolKind) -> usize {
    match kind {
        SymbolKind::Alias => 0,
        SymbolKind::Builtin => 1,
        SymbolKind::Case => 2,
        SymbolKind::Constant => 3,
        SymbolKind::Field => 4,
        SymbolKind::Function => 5,
        SymbolKind::Members => 6,
        SymbolKind::Noun => 7,
        SymbolKind::Record => 8,
        SymbolKind::Rule => 9,
        SymbolKind::Variant => 10,
    }
}
fn canonical_order(
    a: &Candidate,
    b: &Candidate,
    owners: &Owners<'_>,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Ordering, Diagnostic> {
    charge(2)?;
    let order = kind_rank(a.row.key.kind).cmp(&kind_rank(b.row.key.kind));
    if order != Ordering::Equal {
        return Ok(order);
    }
    charge(3)?;
    let order = owners.records[a.owner]
        .canonical_rank
        .cmp(&owners.records[b.owner].canonical_rank);
    if order != Ordering::Equal {
        return Ok(order);
    }
    charge(2)?;
    work::bytes(
        &a.row.canonical[a.name_offset..],
        &b.row.canonical[b.name_offset..],
        charge,
    )
}
fn spelling(
    ordinal: usize,
    ledger: &mut Ledger,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<String, Diagnostic> {
    charge(2)?;
    let mut digits = [b'0'; 16];
    let mut value = ordinal;
    for byte in digits.iter_mut().rev() {
        charge(4)?;
        *byte += (value % 10) as u8;
        value /= 10;
    }
    if value != 0 {
        return Err(invalid(
            "The linked declaration ordinal exceeds its admitted bound.",
            ledger.at,
        ));
    }
    const PREFIX: &str = "$rava_link$";
    let bytes = PREFIX.len() + digits.len();
    ledger.reserve(2 + bytes)?;
    let mut result = String::new();
    result.try_reserve_exact(bytes).map_err(|_| {
        invalid(
            "The host could not reserve an internal declaration name.",
            ledger.at,
        )
    })?;
    ledger.reserve(result.capacity().saturating_sub(bytes))?;
    charge(digits.len() + bytes + 2)?;
    result.push_str(PREFIX);
    result.push_str(std::str::from_utf8(&digits).expect("decimal ASCII"));
    Ok(result)
}

#[cfg(test)]
mod tests;
