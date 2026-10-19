//! The `database` grant kind of launch policies: a folder of database files, the names a program
//! may choose there, separate rights checked per statement, live pool bounds from the profile and
//! optional totals.
use std::path::PathBuf;

/// The driver profile a grant names. Only SQLite is activated in this cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    SqliteV1,
}
impl Driver {
    pub fn parse(text: &str) -> Option<Self> {
        (text == "sqlite-v1").then_some(Self::SqliteV1)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::SqliteV1 => "sqlite-v1",
        }
    }
}

/// The database files a grant may open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Databases {
    /// Any valid name directly in the root.
    Any,
    /// Exactly these names.
    Listed(Vec<String>),
}

/// The rights a grant holds. Each statement is checked by what it does, whichever operation
/// runs it: reading table data needs `read`, changing data needs `write`, a new file needs
/// `create`, and schema changes run only through migrations, which need `migrate`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DatabaseActions {
    pub read: bool,
    pub write: bool,
    pub create: bool,
    pub migrate: bool,
}

/// A grant's bounds. Live bounds default to the profile; totals have no default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DatabaseLimits {
    pub live_leases: Option<u64>,
    pub waiters: Option<u64>,
    pub native_bytes: Option<u64>,
    pub pool_reuse: Option<bool>,
    pub storage_total: Option<u64>,
    pub operations_total: Option<u64>,
    pub work_total: Option<u64>,
    pub rows: Option<u64>,
    pub result_bytes: Option<u64>,
}

/// The profile's live bounds and their ranges.
pub const PROFILE_LIVE_LEASES: u64 = 8;
pub const MAXIMUM_LIVE_LEASES: u64 = 64;
pub const PROFILE_WAITERS: u64 = 32;
pub const MAXIMUM_WAITERS: u64 = 256;
pub const PROFILE_NATIVE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatabasePolicy {
    pub driver: Driver,
    /// The folder, as written; evaluation resolves and pins it.
    pub root: PathBuf,
    pub databases: Databases,
    pub actions: DatabaseActions,
    pub limits: DatabaseLimits,
}

impl DatabasePolicy {
    /// Whether `name` may be opened under this grant: a valid name the grant allows.
    pub fn allows(&self, name: &str) -> bool {
        valid_name(name)
            && match &self.databases {
                Databases::Any => true,
                Databases::Listed(names) => names.iter().any(|listed| listed == name),
            }
    }
    /// The one database a grant names, when it names exactly one.
    pub fn single(&self) -> Option<&str> {
        match &self.databases {
            Databases::Listed(names) if names.len() == 1 => Some(&names[0]),
            _ => None,
        }
    }
}

/// A valid database file name: 1 to 255 bytes of UTF-8 with no `/` or NUL, neither `.` nor
/// `..`, and not ending in SQLite's companion suffixes.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.contains(['/', '\0'])
        && name != "."
        && name != ".."
        && !["-journal", "-wal", "-shm"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_one_file_directly_in_the_root() {
        for name in ["orders.db", "tenant 7", "é.sqlite"] {
            assert!(valid_name(name), "{name}");
        }
        let long = "a".repeat(256);
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\0b",
            "x-journal",
            "x-wal",
            "x-shm",
            long.as_str(),
        ] {
            assert!(!valid_name(name), "{name:?}");
        }
    }

    #[test]
    fn a_grant_allows_its_listed_names_or_any_valid_one() {
        let mut policy = DatabasePolicy {
            driver: Driver::SqliteV1,
            root: PathBuf::from("/srv"),
            databases: Databases::Listed(vec!["orders.db".into()]),
            actions: DatabaseActions::default(),
            limits: DatabaseLimits::default(),
        };
        assert!(policy.allows("orders.db") && !policy.allows("other.db"));
        assert_eq!(policy.single(), Some("orders.db"));
        policy.databases = Databases::Any;
        assert!(policy.allows("other.db") && !policy.allows("../x"));
        assert_eq!(policy.single(), None);
    }
}
