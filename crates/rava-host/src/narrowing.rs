//! Narrowing console and environment grants. Like file narrowing, the new grant shares its
//! ancestors' revocation and totals, and asking for more than the grant holds is refused.
use crate::{
    Entry, Grant, Host, Kind, MAXIMUM_LIVE_GRANTS, MAXIMUM_NARROWINGS, Storage,
    environment::{EnvironmentRequest, Snapshot},
};
use rava_source::environment::valid_name;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize},
};

/// Why a narrowing produced no grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NarrowingIssue {
    /// The grant is not live, or does not hold what was asked for.
    Denied,
    /// An environment name that is not a valid variable name.
    InvalidName,
    /// A registry bound: `live grants` or `grant lineage depth`.
    Limit {
        resource: &'static str,
        limit: usize,
    },
}

impl Host {
    /// A console grant whose writes, together, stay within `total` bytes; every byte also
    /// counts against the grant's own allowance and each total its ancestors set. Reading
    /// standard input counts against none of these totals.
    pub fn limit_console(&mut self, grant: Grant, total: u64) -> Result<Grant, NarrowingIssue> {
        let e = self
            .entry(grant, Kind::Console)
            .map_err(|_| NarrowingIssue::Denied)?;
        let write_limits = e
            .write_limits
            .with_total(total, Some(e.request.maximum as u64))
            .ok_or(NarrowingIssue::Denied)?;
        let cells = e.cells.clone();
        self.narrowed(grant, Kind::Console, |entry| {
            entry.write_limits = write_limits;
            // The console counts its bytes in `cells`, which the lineage shares.
            entry.cells = cells;
        })
    }

    /// An environment grant selecting only `names`, each of which `grant` selects, over the
    /// same captured values.
    pub fn narrow_environment(
        &mut self,
        grant: Grant,
        names: &[String],
    ) -> Result<Grant, NarrowingIssue> {
        self.entry(grant, Kind::Environment)
            .map_err(|_| NarrowingIssue::Denied)?;
        let snapshot = self
            .environments
            .get(&grant.index)
            .cloned()
            .ok_or(NarrowingIssue::Denied)?;
        if names.iter().any(|name| !valid_name(name.as_bytes())) {
            return Err(NarrowingIssue::InvalidName);
        }
        let mut selected = Vec::new();
        for name in names {
            if !snapshot.values.contains_key(name) {
                return Err(NarrowingIssue::Denied);
            }
            if !selected.contains(name) {
                selected.push(name.clone());
            }
        }
        let values = selected
            .iter()
            .map(|name| (name.clone(), snapshot.values[name].clone()))
            .collect();
        let narrowed = self.narrowed(grant, Kind::Environment, |_| {})?;
        self.environments.insert(
            narrowed.index,
            Arc::new(Snapshot {
                request: EnvironmentRequest {
                    name: self.entries[narrowed.index].request.name.clone(),
                    names: selected,
                    maximum_bytes: snapshot.request.maximum_bytes,
                },
                values,
            }),
        );
        Ok(narrowed)
    }

    /// Registers a narrowed copy of `grant`'s entry, changed by `change`.
    pub(crate) fn narrowed(
        &mut self,
        grant: Grant,
        kind: Kind,
        change: impl FnOnce(&mut Entry),
    ) -> Result<Grant, NarrowingIssue> {
        let e = self
            .entry(grant, kind)
            .map_err(|_| NarrowingIssue::Denied)?;
        if e.lineage.len() > MAXIMUM_NARROWINGS {
            return Err(NarrowingIssue::Limit {
                resource: "grant lineage depth",
                limit: MAXIMUM_NARROWINGS,
            });
        }
        let mut request = e.request.clone();
        request.name = format!("{}#{}", request.name, self.narrowings);
        let mut lineage = e.lineage.clone();
        let active = Arc::new(AtomicBool::new(true));
        lineage.push(active.clone());
        let mut entry = Entry {
            request,
            generation: 0,
            active,
            storage: Storage::None,
            cells: Arc::new(AtomicUsize::new(0)),
            lineage,
            narrowed: true,
            released: false,
            reclaimed: false,
            deadline: e.deadline,
            written: e.written.clone(),
            read_totals: e.read_totals.clone(),
            write_limits: e.write_limits.clone(),
            exact: None,
            file_resource_grant: Arc::default(),
            console: e.console,
        };
        change(&mut entry);
        let (index, generation) = self.vacant_slot().ok_or(NarrowingIssue::Limit {
            resource: "live grants",
            limit: MAXIMUM_LIVE_GRANTS,
        })?;
        entry.generation = generation;
        self.place(index, entry);
        self.narrowings += 1;
        Ok(Grant {
            host: self.id,
            index,
            generation,
        })
    }
}
