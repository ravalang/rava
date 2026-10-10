//! Immutable physical originals belonging to portable logical sources.
use super::{WireError, hash, invalid};
use rava_source::{FileId, RevisionId, SourceSnapshot, identity::valid_digest};
use std::{collections::HashMap, sync::Arc};

pub type PhysicalId = (FileId, RevisionId);
const MAX_SOURCE_BYTES: usize = 20 * 1024 * 1024 + 65_536;
const MAX_METADATA_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct PhysicalSource {
    pub key: String,
    pub digest: String,
    pub snapshot: Arc<SourceSnapshot>,
}
/// Logical equality retains each physical source's name, FileId and revision.
/// Hash indexes are private lookup structures; portable ordering is caller-owned.
#[derive(Clone, Debug, Default)]
pub struct PhysicalSources {
    rows: Vec<PhysicalSource>,
    physical: HashMap<(u64, u64), usize>,
    logical: HashMap<String, usize>,
    source_bytes: usize,
    metadata_bytes: usize,
}
impl PhysicalSources {
    pub(crate) fn rows(&self) -> &[PhysicalSource] {
        &self.rows
    }
    pub fn sources(&self) -> impl Iterator<Item = &PhysicalSource> {
        self.rows.iter()
    }
    pub fn get(&self, id: PhysicalId) -> Option<&PhysicalSource> {
        self.get_numbers((id.0.number(), id.1.number()))
    }
    pub(crate) fn get_numbers(&self, id: (u64, u64)) -> Option<&PhysicalSource> {
        self.rows.get(*self.physical.get(&id)?)
    }
    pub fn representative(&self, key: &str) -> Option<&PhysicalSource> {
        self.rows.get(*self.logical.get(key)?)
    }
    pub fn insert(
        &mut self,
        key: &str,
        digest: &str,
        source: Arc<SourceSnapshot>,
    ) -> Result<(), WireError> {
        if source.text().len() > MAX_SOURCE_BYTES || source.name().len() > 16_384 {
            return Err(WireError::Limit);
        }
        if !valid_digest(key) || !valid_digest(digest) || hash(source.text().as_bytes()) != digest {
            return Err(invalid("physical source identity"));
        }
        let id = (source.file().number(), source.revision().number());
        if self.physical.contains_key(&id) {
            return Err(invalid("duplicate physical source revision"));
        }
        let representative = self.representative(key);
        if representative.is_some_and(|prior| {
            prior.digest != digest || prior.snapshot.text().as_bytes() != source.text().as_bytes()
        }) {
            return Err(invalid("equivalent source bytes differ"));
        }
        let first = representative.is_none();
        let source_bytes = self
            .source_bytes
            .checked_add(source.text().len())
            .ok_or(WireError::Limit)?;
        // Include retained strings, Arc/name references, rows and both hash
        // indexes. Eight slots per entry cover their small-table and growth
        // capacity, including old/new buckets during reserve.
        let cost = source
            .name()
            .len()
            .checked_add(key.len() * 2 + digest.len())
            .and_then(|n| {
                n.checked_add(
                    8 * (std::mem::size_of::<PhysicalSource>()
                        + std::mem::size_of::<(PhysicalId, usize)>()
                        + std::mem::size_of::<(String, usize)>()),
                )
            })
            .ok_or(WireError::Limit)?;
        let metadata_bytes = self
            .metadata_bytes
            .checked_add(cost)
            .ok_or(WireError::Limit)?;
        if source.name().len() > 16_384
            || source_bytes > MAX_SOURCE_BYTES
            || metadata_bytes > MAX_METADATA_BYTES
        {
            return Err(WireError::Limit);
        }
        let key = copied(key)?;
        let digest = copied(digest)?;
        let logical_key = first.then(|| copied(&key)).transpose()?;
        self.rows.try_reserve(1).map_err(|_| WireError::Limit)?;
        self.physical.try_reserve(1).map_err(|_| WireError::Limit)?;
        if first {
            self.logical.try_reserve(1).map_err(|_| WireError::Limit)?;
        }
        let index = self.rows.len();
        self.physical.insert(id, index);
        if let Some(logical_key) = logical_key {
            self.logical.insert(logical_key, index);
        }
        self.rows.push(PhysicalSource {
            key,
            digest,
            snapshot: source,
        });
        self.source_bytes = source_bytes;
        self.metadata_bytes = metadata_bytes;
        Ok(())
    }
    pub fn bind_equivalent(
        &mut self,
        key: &str,
        source: Arc<SourceSnapshot>,
    ) -> Result<(), WireError> {
        let digest = copied(
            &self
                .representative(key)
                .ok_or_else(|| invalid("unknown equivalent source"))?
                .digest,
        )?;
        self.insert(key, &digest, source)
    }
}
fn copied(value: &str) -> Result<String, WireError> {
    let mut copy = String::new();
    copy.try_reserve_exact(value.len())
        .map_err(|_| WireError::Limit)?;
    copy.push_str(value);
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};

    #[test]
    fn physical_source_bytes_include_each_equivalent_copy_at_the_limit() {
        let mut store = SourceStore::default();
        let full = vec![b'x'; 1024 * 1024];
        let key = "a".repeat(64);
        let digest = hash(&full);
        let mut map = PhysicalSources::default();
        for index in 0..20 {
            map.insert(
                &key,
                &digest,
                store
                    .add(index.to_string(), &full, SourceLimit::default())
                    .unwrap(),
            )
            .unwrap();
        }
        let tail = vec![b'y'; 65_536];
        map.insert(
            &"b".repeat(64),
            &hash(&tail),
            store.add("tail", &tail, SourceLimit::default()).unwrap(),
        )
        .unwrap();
        assert_eq!(map.source_bytes, MAX_SOURCE_BYTES);
        let extra = store.add("extra", b"z", SourceLimit::default()).unwrap();
        assert_eq!(
            map.insert(&"c".repeat(64), &hash(b"z"), extra),
            Err(WireError::Limit)
        );
        assert_eq!(map.sources().count(), 21);
    }

    #[test]
    fn empty_physical_copies_charge_metadata_and_admit_before_retaining() {
        let mut store = SourceStore::default();
        let key = "a".repeat(64);
        let digest = hash(b"");
        let mut map = PhysicalSources::default();
        loop {
            let source = store
                .add("n".repeat(16_384), b"", SourceLimit::default())
                .unwrap();
            let prior = map.sources().count();
            if map.insert(&key, &digest, source.clone()) == Err(WireError::Limit) {
                assert_eq!(map.sources().count(), prior);
                assert!(map.get((source.file(), source.revision())).is_none());
                assert!(map.metadata_bytes <= MAX_METADATA_BYTES);
                break;
            }
        }
        assert_eq!(map.source_bytes, 0);
    }
}
