//! The `local-v1` host profile: verified-language execution with finite live and structural
//! defaults. A profile supplies bounds; it never grants a resource or an action.
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Profile {
    pub name: &'static str,
    /// Encoded bytes of a launch document.
    pub maximum_policy_bytes: usize,
    /// Table and array nesting of a launch document.
    pub maximum_nesting: usize,
    pub maximum_grants: usize,
    pub maximum_bindings: usize,
    /// Entries in one selector list, such as an environment grant's names.
    pub maximum_selector_entries: usize,
    /// Selector entries across the whole document.
    pub maximum_selectors: usize,
    /// UTF-8 bytes of one scalar text value.
    pub maximum_text_bytes: usize,
    /// Bytes of one whole-file read; streams are not capped by it.
    pub maximum_buffered_read_bytes: u64,
    pub maximum_entries: u64,
    pub maximum_cells: u64,
    pub maximum_tasks: u64,
    pub maximum_snapshot_bytes: u64,
    pub maximum_url_bytes: u64,
}

pub const LOCAL_V1: Profile = Profile {
    name: "local-v1",
    maximum_policy_bytes: 1 << 20,
    maximum_nesting: 16,
    maximum_grants: 256,
    maximum_bindings: 256,
    maximum_selector_entries: 256,
    maximum_selectors: 4096,
    maximum_text_bytes: 16 << 10,
    maximum_buffered_read_bytes: 8 << 20,
    maximum_entries: 65_536,
    maximum_cells: 65_536,
    maximum_tasks: 6,
    maximum_snapshot_bytes: 64 << 10,
    maximum_url_bytes: 4096,
};

/// The enforcement contract `local-v1` provides, as a plan states it.
pub const LOCAL_V1_ENFORCEMENT: &str =
    "verified-language execution; the runtime and native closure are trusted";

impl Profile {
    /// The SHA-256 of the profile's canonical JSON: its identity in a plan.
    pub fn identity(&self) -> String {
        let value = serde_json::to_value(self).expect("a profile serializes");
        crate::hash(crate::policy::canonical_json(&value).as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_identity_names_every_bound() {
        let identity = LOCAL_V1.identity();
        assert_eq!(identity.len(), 64);
        let mut changed = LOCAL_V1;
        changed.maximum_tasks = 7;
        assert_ne!(changed.identity(), identity);
    }
}
