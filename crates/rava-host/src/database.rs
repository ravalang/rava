//! Database grants: a launch grant's policy, the one pool allowance its narrowings share, and
//! selection of one database by name. The SQLite driver and its pinned-directory VFS sit beside
//! this module.
use crate::{Grant, Host, HostError, Kind, Persistence, Request, database_policy::DatabasePolicy};
use std::{collections::BTreeMap, sync::Arc};

/// One installed database grant: its policy, with the root pinned at launch.
#[derive(Debug)]
pub(crate) struct DatabaseGrantState {
    pub policy: DatabasePolicy,
}

/// All database grants of a host and its task hosts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Databases {
    pub grants: BTreeMap<usize, Arc<DatabaseGrantState>>,
}

impl Host {
    /// Install a database grant. Nothing is opened: acquisition opens or creates a file.
    pub fn database_grant(
        &mut self,
        name: &str,
        policy: DatabasePolicy,
    ) -> Result<Grant, HostError> {
        let grant = self.grant_entry(Request {
            file_policy: None,
            provider: None,
            name: name.to_owned(),
            kind: Kind::Database,
            root: Some(policy.root.clone()),
            // The grant's bounds live in its policy; the entry's maximum is unused.
            maximum: 1,
            persistence: Persistence::Written,
        })?;
        self.databases
            .grants
            .insert(grant.index, Arc::new(DatabaseGrantState { policy }));
        Ok(grant)
    }

    /// The policy of a live database grant.
    pub fn database_policy(&self, grant: Grant) -> Option<&DatabasePolicy> {
        self.entry(grant, Kind::Database).ok()?;
        self.databases
            .grants
            .get(&grant.index)
            .map(|state| &state.policy)
    }
}
