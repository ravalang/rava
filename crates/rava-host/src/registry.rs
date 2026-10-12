//! The live grant registry. The host holds at most 256 live entries. A narrowed
//! entry that the runtime has released, and that no stream or resource still uses, gives its slot
//! back; the slot's next entry has a new generation, so a stale `Grant` is refused. Reclaiming is
//! not revoking: the entry's revocation flag and ledgers stay with any descendant that shares them.
use crate::{Entry, Grant, Host, Storage};
use std::sync::atomic::Ordering;

/// Live entries a host holds at once.
pub const MAXIMUM_LIVE_GRANTS: usize = 256;
/// Narrowings in one chain: a root grant and at most this many narrowed descendants.
pub const MAXIMUM_NARROWINGS: usize = 32;

impl Grant {
    /// The number a runtime value carries for this grant: its slot and generation, so a number
    /// kept after its slot was reused names nothing.
    pub fn number(&self) -> u128 {
        (u128::from(self.generation) << 8) | self.index as u128
    }
}

impl Host {
    /// The grant a runtime number names on this host, if it is well formed.
    pub fn grant_of(&self, number: u128) -> Option<Grant> {
        let index = (number & 0xff) as usize;
        let generation = u64::try_from(number >> 8).ok()?;
        (generation > 0).then_some(Grant {
            host: self.id,
            index,
            generation,
        })
    }

    /// Entries registered and not reclaimed.
    pub(crate) fn live_grants(&self) -> usize {
        self.entries.len() - self.free.len()
    }

    /// The slot and generation the next entry takes. When every slot is live, released entries
    /// that nothing uses are reclaimed first; `None` means the registry is full. The slot stays
    /// vacant until `place` fills it.
    pub(crate) fn vacant_slot(&mut self) -> Option<(usize, u64)> {
        if self.live_grants() >= MAXIMUM_LIVE_GRANTS {
            self.reclaim_released();
        }
        if self.live_grants() >= MAXIMUM_LIVE_GRANTS {
            return None;
        }
        Some(match self.free.last() {
            Some(&index) => (index, self.entries[index].generation),
            None => (self.entries.len(), 1),
        })
    }

    /// Stores a new entry in the slot `vacant_slot` gave.
    pub(crate) fn place(&mut self, index: usize, entry: Entry) {
        place(&mut self.entries, &mut self.free, index, entry);
    }

    /// The runtime holds no value of this grant any longer. A narrowed entry is reclaimed as
    /// soon as no stream or resource uses it; a launch grant keeps its slot for the whole run.
    pub fn release(&mut self, g: Grant) {
        let Some(e) = self.entries.get_mut(g.index) else {
            return;
        };
        if g.host != self.id || e.generation != g.generation || e.reclaimed || !e.narrowed {
            return;
        }
        e.released = true;
        self.reclaim_if_unused(g.index);
    }

    pub(crate) fn reclaim_released(&mut self) {
        for index in 0..self.entries.len() {
            if self.entries[index].released && !self.entries[index].reclaimed {
                self.reclaim_if_unused(index);
            }
        }
    }

    /// Reclaims a released entry once no stream, Cell or table resource still holds it.
    pub(crate) fn reclaim_if_unused(&mut self, index: usize) {
        let e = &self.entries[index];
        if !e.released || e.reclaimed || e.cells.load(Ordering::Acquire) != 0 {
            return;
        }
        let generation = e.generation;
        if self
            .streams
            .values()
            .any(|stream| stream.grant_slot() == (index, generation))
        {
            return;
        }
        let table_grant = e.file_resource_grant.lock().ok().and_then(|g| *g);
        if let Some(table_grant) = table_grant {
            let Ok(mut table) = self.table() else {
                return;
            };
            if !table.retire_grant(table_grant) {
                return;
            }
        }
        self.environments.remove(&index);
        let e = &mut self.entries[index];
        e.reclaimed = true;
        e.storage = Storage::None;
        e.exact = None;
        // A slot whose generation cannot advance is never reused.
        if let Some(next) = e.generation.checked_add(1) {
            e.generation = next;
            self.free.push(index);
        }
    }
}

/// `Host::place` on the registry's fields, for callers that hold other host fields borrowed.
pub(crate) fn place(entries: &mut Vec<Entry>, free: &mut Vec<usize>, index: usize, entry: Entry) {
    if index == entries.len() {
        entries.push(entry);
    } else {
        if free.last() == Some(&index) {
            free.pop();
        }
        entries[index] = entry;
    }
}
