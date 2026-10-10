//! Bulk physical originals with measured deterministic lookup and alias indexes.
use super::*;
use rava_source::{SourceLimit, SourceStore};
use std::mem::size_of;
const MAX_METADATA: usize = 32 * 1024 * 1024;
const MAX_MODULE: usize = 20 * 1024 * 1024;
const MAX_EXAMPLE: usize = 65_536;
const MAX_ROWS: usize = 4097 * 257 + 64 + 1;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResolvedSourceKind {
    Module,
    Manifest,
    Example,
}
#[derive(Clone, Copy)]
pub struct ResolvedSourceInput<'a> {
    pub kind: ResolvedSourceKind,
    pub key: &'a str,
    pub digest: &'a str,
    pub original: (u64, u64),
    pub name: &'a str,
    pub text: &'a str,
}
pub(super) struct Row {
    pub original: (u64, u64),
    pub kind: ResolvedSourceKind,
    pub source: PhysicalSource,
}
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Alias {
    original: (u64, u64),
    row: usize,
}
pub(super) struct Resolved {
    pub rows: Vec<Row>,
    physical: Vec<usize>,
    logical: Vec<usize>,
    exact: Vec<usize>,
    aliases: Vec<Alias>,
    retained: usize,
    used: usize,
}
struct Budget {
    used: usize,
}
impl Budget {
    fn new(used: usize) -> Result<Self, WireError> {
        if used > MAX_METADATA {
            Err(WireError::Limit)
        } else {
            Ok(Self { used })
        }
    }
    fn add(&mut self, n: usize) -> Result<(), WireError> {
        self.used = self
            .used
            .checked_add(n)
            .filter(|n| *n <= MAX_METADATA)
            .ok_or(WireError::Limit)?;
        Ok(())
    }
    fn vector<T>(&mut self, n: usize) -> Result<Vec<T>, WireError> {
        self.add(n.checked_mul(size_of::<T>()).ok_or(WireError::Limit)?)?;
        let mut v = Vec::new();
        v.try_reserve_exact(n).map_err(|_| WireError::Limit)?;
        self.add(
            v.capacity()
                .saturating_sub(n)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(v)
    }
}
fn copy(value: &str) -> Result<String, WireError> {
    let mut result = String::new();
    result
        .try_reserve_exact(value.len())
        .map_err(|_| WireError::Limit)?;
    result.push_str(value);
    Ok(result)
}
fn digest(bytes: &[u8]) -> [u8; 64] {
    let hash = Sha256::digest(bytes);
    let mut out = [0; 64];
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, b) in hash.iter().enumerate() {
        out[2 * i] = HEX[(b >> 4) as usize];
        out[2 * i + 1] = HEX[(b & 15) as usize];
    }
    out
}
fn lines(text: &str) -> usize {
    let mut count = 1;
    let mut bytes = text.bytes().peekable();
    while let Some(b) = bytes.next() {
        if b == b'\r' {
            count += 1;
            if bytes.peek() == Some(&b'\n') {
                bytes.next();
            }
        } else if b == b'\n' {
            count += 1;
        }
    }
    count
}
fn id(source: &SourceSnapshot) -> (u64, u64) {
    (source.file().number(), source.revision().number())
}
impl Resolved {
    pub fn new<'a>(
        snapshot: &str,
        inputs: impl ExactSizeIterator<Item = ResolvedSourceInput<'a>> + Clone,
        retained: usize,
    ) -> Result<(Self, String), WireError> {
        if !valid_digest(snapshot) || inputs.len() > MAX_ROWS {
            return Err(invalid("resolved source-map snapshot or count"));
        }
        let count = inputs.len();
        let mut budget = Budget::new(retained)?;
        budget.add(size_of::<SourceMap>())?;
        budget.add(snapshot.len())?;
        // Freeze borrowed rows before measuring: cloning an iterator does not
        // establish that a stateful closure will yield the same values twice.
        budget.add(size_of::<Vec<ResolvedSourceInput<'a>>>())?;
        let mut input_rows = budget.vector::<ResolvedSourceInput<'a>>(count)?;
        for input in inputs {
            if input_rows.len() == count {
                return Err(invalid("resolved source iterator count"));
            }
            input_rows.push(input);
        }
        if input_rows.len() != count {
            return Err(invalid("resolved source iterator count"));
        }
        let frozen_bytes = size_of::<Vec<ResolvedSourceInput<'a>>>()
            + input_rows.capacity() * size_of::<ResolvedSourceInput<'a>>();
        let mut modules = 0usize;
        let mut examples = 0usize;
        let mut example_count = 0usize;
        let mut previous = None;
        let mut scratch = 0usize;
        for input in &input_rows {
            if input.original.0 == 0
                || previous.is_some_and(|p| p >= input.original)
                || !valid_digest(input.key)
                || !valid_digest(input.digest)
                || input.name.len() > 16_384
            {
                return Err(invalid("resolved source original or identity"));
            }
            previous = Some(input.original);
            let line_bytes = lines(input.text)
                .checked_mul(size_of::<usize>())
                .ok_or(WireError::Limit)?;
            budget.add(size_of::<SourceSnapshot>() + size_of::<[usize; 8]>())?;
            budget.add(input.name.len())?;
            budget.add(input.key.len() + input.digest.len())?;
            budget.add(line_bytes)?;
            match input.kind {
                ResolvedSourceKind::Manifest => budget.add(input.text.len())?,
                ResolvedSourceKind::Module => {
                    modules = modules
                        .checked_add(input.text.len())
                        .filter(|n| *n <= MAX_MODULE)
                        .ok_or(WireError::Limit)?;
                }
                ResolvedSourceKind::Example => {
                    example_count += 1;
                    examples = examples
                        .checked_add(input.text.len())
                        .filter(|n| *n <= MAX_EXAMPLE)
                        .ok_or(WireError::Limit)?;
                    if example_count > 1 {
                        return Err(invalid("one generated example source"));
                    }
                }
            }
            scratch = scratch.max(
                line_bytes
                    .saturating_mul(3)
                    .saturating_add(input.name.len())
                    .saturating_add(1024),
            );
        }
        budget.add(scratch)?;
        let mut rows = budget.vector::<Row>(count)?;
        let mut physical = budget.vector::<usize>(count)?;
        let mut logical = budget.vector::<usize>(count)?;
        let mut exact = budget.vector::<usize>(count)?;
        let mut aliases = budget.vector::<Alias>(count.checked_mul(2).ok_or(WireError::Limit)?)?;
        let snapshot_copy = copy(snapshot)?;
        budget.add(snapshot_copy.capacity().saturating_sub(snapshot.len()))?;
        for input in &input_rows {
            if input.digest.as_bytes() != digest(input.text.as_bytes()) {
                return Err(invalid("resolved source digest"));
            }
            let key = copy(input.key)?;
            let hash = copy(input.digest)?;
            budget.add(key.capacity().saturating_sub(input.key.len()))?;
            budget.add(hash.capacity().saturating_sub(input.digest.len()))?;
            let source = SourceStore::default()
                .add(
                    input.name,
                    input.text.as_bytes(),
                    SourceLimit {
                        max_bytes: match input.kind {
                            ResolvedSourceKind::Manifest => MAX_METADATA,
                            ResolvedSourceKind::Module => MAX_MODULE,
                            ResolvedSourceKind::Example => MAX_EXAMPLE,
                        },
                    },
                )
                .map_err(|_| WireError::Limit)?;
            let index = rows.len();
            physical.push(index);
            logical.push(index);
            exact.push(index);
            aliases.push(Alias {
                original: input.original,
                row: index,
            });
            aliases.push(Alias {
                original: id(&source),
                row: index,
            });
            rows.push(Row {
                original: input.original,
                kind: input.kind,
                source: PhysicalSource {
                    key,
                    digest: hash,
                    snapshot: source,
                },
            });
        }
        if rows.len() != count {
            return Err(invalid("resolved source iterator count"));
        }
        physical.sort_unstable_by_key(|&i| id(&rows[i].source.snapshot));
        logical.sort_unstable_by(|&a, &b| {
            (&rows[a].source.key, rows[a].original).cmp(&(&rows[b].source.key, rows[b].original))
        });
        for pair in logical.windows(2) {
            let a = &rows[pair[0]];
            let b = &rows[pair[1]];
            if a.source.key == b.source.key
                && (a.kind != b.kind
                    || a.source.digest != b.source.digest
                    || a.source.snapshot.text() != b.source.snapshot.text())
            {
                return Err(invalid("equivalent resolved source kind or bytes"));
            }
        }
        logical.dedup_by(|a, b| rows[*a].source.key == rows[*b].source.key);
        exact.sort_unstable_by(|&a, &b| {
            let a = &rows[a];
            let b = &rows[b];
            (
                a.source.snapshot.name(),
                &a.source.digest,
                a.source.snapshot.text().len(),
                &a.source.key,
                a.original,
            )
                .cmp(&(
                    b.source.snapshot.name(),
                    &b.source.digest,
                    b.source.snapshot.text().len(),
                    &b.source.key,
                    b.original,
                ))
        });
        aliases.sort_unstable();
        aliases.dedup();
        drop(input_rows);
        budget.used -= scratch + frozen_bytes;
        Ok((
            Self {
                rows,
                physical,
                logical,
                exact,
                aliases,
                retained,
                used: budget.used,
            },
            snapshot_copy,
        ))
    }
    pub fn metadata_bytes(&self) -> usize {
        self.used - self.retained
    }
    pub fn get(&self, physical: PhysicalId) -> Option<&PhysicalSource> {
        let target = (physical.0.number(), physical.1.number());
        let at = self
            .physical
            .binary_search_by_key(&target, |&i| id(&self.rows[i].source.snapshot))
            .ok()?;
        Some(&self.rows[self.physical[at]].source)
    }
    pub fn logical(&self, key: &str) -> Option<&PhysicalSource> {
        let at = self
            .logical
            .binary_search_by(|&i| self.rows[i].source.key.as_str().cmp(key))
            .ok()?;
        Some(&self.rows[self.logical[at]].source)
    }
    pub fn count(&self) -> usize {
        self.logical.len()
    }
    pub fn original(&self, original: (u64, u64)) -> Option<&PhysicalSource> {
        self.rows
            .binary_search_by_key(&original, |row| row.original)
            .ok()
            .map(|at| &self.rows[at].source)
    }
    pub fn aliases(&self, original: (u64, u64)) -> AliasTargets<'_> {
        let start = self.aliases.partition_point(|a| a.original < original);
        let end = self.aliases.partition_point(|a| a.original <= original);
        AliasTargets::Resolved {
            rows: &self.rows,
            aliases: self.aliases[start..end].iter(),
        }
    }
    fn exact(&self, name: &str, hash: &str, length: usize) -> Result<usize, WireError> {
        let compare = |&i: &usize| {
            let row = &self.rows[i].source;
            (
                row.snapshot.name(),
                row.digest.as_str(),
                row.snapshot.text().len(),
            )
                .cmp(&(name, hash, length))
        };
        let start = self.exact.partition_point(|i| compare(i).is_lt());
        let end = self.exact.partition_point(|i| !compare(i).is_gt());
        if start == end {
            return Err(invalid("unretained source identity"));
        }
        let first = self.exact[start];
        let last = self.exact[end - 1];
        if self.rows[first].source.key != self.rows[last].source.key {
            return Err(invalid("ambiguous retained source identity"));
        }
        Ok(first)
    }
    fn merged(
        &self,
        values: impl ExactSizeIterator<Item = Result<Alias, WireError>>,
    ) -> Result<(Vec<Alias>, usize), WireError> {
        let mut budget = Budget::new(self.used)?;
        budget.add(size_of::<Vec<Alias>>())?;
        let count = self
            .aliases
            .len()
            .checked_add(values.len())
            .ok_or(WireError::Limit)?;
        let mut output = budget.vector::<Alias>(count)?;
        output.extend_from_slice(&self.aliases);
        for value in values {
            if output.len() == count {
                return Err(invalid("resolved alias iterator count"));
            }
            output.push(value?);
        }
        if output.len() != count {
            return Err(invalid("resolved alias iterator count"));
        }
        output.sort_unstable();
        output.dedup();
        let used =
            budget.used - self.aliases.capacity() * size_of::<Alias>() - size_of::<Vec<Alias>>();
        Ok((output, used))
    }
    pub fn bind_snapshots<'a>(
        &mut self,
        sources: impl ExactSizeIterator<Item = &'a SourceSnapshot>,
    ) -> Result<(), WireError> {
        let (aliases, used) = self.merged(sources.map(|source| {
            let row = if let Some(row) = self
                .physical
                .binary_search_by_key(&id(source), |&i| id(&self.rows[i].source.snapshot))
                .ok()
                .map(|i| self.physical[i])
            {
                let retained = &self.rows[row].source.snapshot;
                if retained.name() != source.name() || retained.text() != source.text() {
                    return Err(invalid("bound source revision differs"));
                }
                row
            } else {
                let hash = digest(source.text().as_bytes());
                let hash = std::str::from_utf8(&hash).expect("hexadecimal");
                let row = self.exact(source.name(), hash, source.text().len())?;
                if self.rows[row].source.snapshot.text() != source.text() {
                    return Err(invalid("bound source bytes differ"));
                }
                row
            };
            Ok(Alias {
                original: id(source),
                row,
            })
        }))?;
        self.aliases = aliases;
        self.used = used;
        Ok(())
    }
    pub fn bind_originals<'a>(
        &mut self,
        sources: impl ExactSizeIterator<Item = ((u64, u64), &'a SourceSnapshot)>,
    ) -> Result<(), WireError> {
        let (aliases, used) = self.merged(sources.map(|(original, source)| {
            let row = self
                .rows
                .binary_search_by_key(&original, |row| row.original)
                .map_err(|_| invalid("unknown captured source original"))?;
            let retained = &self.rows[row].source.snapshot;
            if retained.name() != source.name() || retained.text() != source.text() {
                return Err(invalid("restored original differs from its captured bytes"));
            }
            Ok(Alias {
                original: id(source),
                row,
            })
        }))?;
        self.aliases = aliases;
        self.used = used;
        Ok(())
    }
    pub fn bind_native(&mut self, table: &native::Table) -> Result<(), WireError> {
        let (aliases, used) = self.merged(table.sources.iter().map(|source| {
            if source.file_id == 0 || !valid_digest(&source.hash) {
                return Err(invalid("native source identity"));
            }
            let row = match self
                .rows
                .binary_search_by_key(&(source.file_id, source.revision), |row| row.original)
            {
                Ok(row) => {
                    let retained = &self.rows[row].source;
                    if retained.snapshot.name() != source.name
                        || retained.digest != source.hash
                        || retained.snapshot.text().len() != source.bytes
                    {
                        return Err(invalid("native captured original differs"));
                    }
                    row
                }
                Err(_) => self.exact(&source.name, &source.hash, source.bytes)?,
            };
            Ok(Alias {
                original: (source.file_id, source.revision),
                row,
            })
        }))?;
        self.aliases = aliases;
        self.used = used;
        Ok(())
    }
}
pub(super) enum SourceRows<'a> {
    Legacy(std::slice::Iter<'a, PhysicalSource>),
    Resolved(std::slice::Iter<'a, Row>),
}
impl<'a> Iterator for SourceRows<'a> {
    type Item = &'a PhysicalSource;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Legacy(rows) => rows.next(),
            Self::Resolved(rows) => rows.next().map(|row| &row.source),
        }
    }
}
pub(super) enum AliasTargets<'a> {
    Legacy(std::slice::Iter<'a, PhysicalId>),
    Resolved {
        rows: &'a [Row],
        aliases: std::slice::Iter<'a, Alias>,
    },
}
impl Iterator for AliasTargets<'_> {
    type Item = PhysicalId;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Legacy(ids) => ids.next().copied(),
            Self::Resolved { rows, aliases } => aliases.next().map(|alias| {
                let source = &rows[alias.row].source.snapshot;
                (source.file(), source.revision())
            }),
        }
    }
}
impl SourceMap {
    pub fn from_resolved<'a>(
        snapshot: &str,
        inputs: impl ExactSizeIterator<Item = ResolvedSourceInput<'a>> + Clone,
        retained_metadata_bytes: usize,
    ) -> Result<Self, WireError> {
        let (resolved, snapshot) = Resolved::new(snapshot, inputs, retained_metadata_bytes)?;
        Ok(Self {
            snapshot,
            entries: BTreeMap::new(),
            aliases: BTreeMap::new(),
            physical: PhysicalSources::default(),
            source_bytes: 0,
            resolved: Some(resolved),
        })
    }
    pub fn resolved_metadata_bytes(&self) -> Option<usize> {
        self.resolved.as_ref().map(Resolved::metadata_bytes)
    }
    /// Update the external metadata that coexists with later alias transactions.
    pub fn set_resolved_retained_metadata(&mut self, retained: usize) -> Result<(), WireError> {
        let Some(resolved) = &mut self.resolved else {
            return Ok(());
        };
        let mut budget = Budget::new(retained)?;
        budget.add(resolved.metadata_bytes())?;
        resolved.retained = retained;
        resolved.used = budget.used;
        Ok(())
    }
    pub fn resolved_original(&self, file: u64, revision: u64) -> Option<&PhysicalSource> {
        self.resolved.as_ref()?.original((file, revision))
    }
    /// Number of retained physical originals in the admitted resolved inventory.
    pub fn resolved_original_count(&self) -> Option<usize> {
        self.resolved.as_ref().map(|resolved| resolved.rows.len())
    }
    /// Join compiler-restored snapshots to their checked captured originals.
    pub fn bind_resolved_originals<'a>(
        &mut self,
        sources: impl ExactSizeIterator<Item = ((u64, u64), &'a SourceSnapshot)>,
    ) -> Result<(), WireError> {
        self.resolved
            .as_mut()
            .ok_or_else(|| invalid("resolved original binding requires a resolved map"))?
            .bind_originals(sources)
    }
    pub fn bind_sources<'a>(
        &mut self,
        sources: impl ExactSizeIterator<Item = &'a SourceSnapshot>,
    ) -> Result<(), WireError> {
        if let Some(resolved) = &mut self.resolved {
            return resolved.bind_snapshots(sources);
        }
        for source in sources {
            self.bind_source(source)?;
        }
        Ok(())
    }
    pub(super) fn physical_get(&self, id: PhysicalId) -> Option<&PhysicalSource> {
        match &self.resolved {
            Some(resolved) => resolved.get(id),
            None => self.physical.get(id),
        }
    }
    pub(super) fn source_rows(&self) -> SourceRows<'_> {
        match &self.resolved {
            Some(resolved) => SourceRows::Resolved(resolved.rows.iter()),
            None => SourceRows::Legacy(self.physical.rows().iter()),
        }
    }
    pub(super) fn logical_row(&self, key: &str) -> Option<&PhysicalSource> {
        match &self.resolved {
            Some(resolved) => resolved.logical(key),
            None => self.entries.get(key).and_then(|id| self.physical.get(*id)),
        }
    }
    pub(super) fn logical_count(&self) -> usize {
        match &self.resolved {
            Some(resolved) => resolved.count(),
            None => self.entries.len(),
        }
    }
    pub(super) fn alias_targets(&self, original: (u64, u64)) -> Option<AliasTargets<'_>> {
        match &self.resolved {
            Some(resolved) => Some(resolved.aliases(original)),
            None => self
                .aliases
                .get(&original)
                .map(|ids| AliasTargets::Legacy(ids.iter())),
        }
    }
}

#[cfg(test)]
mod tests;
