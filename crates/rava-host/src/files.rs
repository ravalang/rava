//! Filesystem domain values and admission (Design 124).
use super::*;
use crate::transport::Cancellation;

/// The file actions a grant allows. Reads use `read`, `inspect` and `list`; writes use
/// `create`, `replace`, `rename` and `remove`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Actions(u8);
impl Actions {
    pub const NONE: Self = Self(0);
    pub const READ: Self = Self(1);
    pub const INSPECT: Self = Self(2);
    pub const LIST: Self = Self(4);
    pub const CREATE: Self = Self(8);
    pub const REPLACE: Self = Self(16);
    pub const RENAME: Self = Self(32);
    pub const REMOVE: Self = Self(64);
    /// Every read action, as a legacy file-read grant allows.
    pub const ALL_READ: Self = Self(1 | 2 | 4);
    /// The write actions a legacy file-write grant allows without `remove = true`.
    pub const LEGACY_WRITE: Self = Self(8 | 16 | 32);
    const NAMES: [(&'static str, Self); 7] = [
        ("read", Self::READ),
        ("inspect", Self::INSPECT),
        ("list", Self::LIST),
        ("create", Self::CREATE),
        ("replace", Self::REPLACE),
        ("rename", Self::RENAME),
        ("remove", Self::REMOVE),
    ];
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
    /// The action a policy spells `name`.
    pub fn named(name: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, a)| *a)
    }
    /// The names of the actions this set holds, in their fixed order.
    pub fn names(self) -> Vec<&'static str> {
        Self::NAMES
            .iter()
            .filter(|(_, a)| a.0 != 0 && self.contains(*a))
            .map(|(n, _)| *n)
            .collect()
    }
    pub const fn is_read_only(self) -> bool {
        self.0 & !Self::ALL_READ.0 == 0
    }
    pub const fn is_write_only(self) -> bool {
        self.0 & Self::ALL_READ.0 == 0
    }
}
/// What a file grant's root covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The folder and everything below it.
    Tree,
    /// The folder's own entries only.
    Direct,
    /// Exactly one file; the grant's root path names it.
    Exact,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub maximum_entries: usize,
    pub actions: Actions,
    pub scope: Scope,
    /// Legacy file-read grants bound each opened stream by the request's maximum. Launch
    /// policies bound only whole reads; streams run to the end of the file unless
    /// `maximum_stream_bytes` bounds them.
    pub bounded_streams: bool,
    /// A launch policy's bound on the bytes one opened stream may read.
    pub maximum_stream_bytes: Option<u64>,
    /// Bytes the grant and its narrowings may read in total; `None` is no total.
    pub read_total: Option<u64>,
}
impl Default for Policy {
    /// A legacy grant: a whole tree, every read action, and every write action but removal.
    fn default() -> Self {
        Self {
            maximum_entries: 65_536,
            actions: Actions::ALL_READ.union(Actions::LEGACY_WRITE),
            scope: Scope::Tree,
            bounded_streams: true,
            maximum_stream_bytes: None,
            read_total: None,
        }
    }
}
impl Policy {
    /// A legacy manifest grant's policy.
    pub fn legacy(maximum_entries: usize, remove: bool) -> Self {
        let mut policy = Self {
            maximum_entries,
            ..Self::default()
        };
        if remove {
            policy.actions = policy.actions.union(Actions::REMOVE);
        }
        policy
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Link,
    Other,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<i128>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub parent: Vec<Vec<u8>>,
    pub name: Vec<u8>,
    pub info: Info,
    pub depth: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub completed: usize,
    pub uncertain: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Issue {
    Missing,
    Denied,
    AlreadyExists,
    NotADirectory,
    IsADirectory,
    NotEmpty,
    LinkInPath,
    TooManyEntries,
    UnsupportedGuarantee,
    Interrupted(Progress),
    Other(&'static str),
    InvalidSnapshot,
}
/// Execution admission stays distinct from a grant's typed limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Domain(Issue),
    GuardUnavailable,
    Directions,
    Allocation,
    /// A grant registry bound: `live grants` or `grant lineage depth`.
    GrantLimit {
        resource: &'static str,
        limit: usize,
    },
    Steps,
    Depth,
    ExecutionProgress {
        fault: ExecutionLimit,
        progress: Progress,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionLimit {
    GuardUnavailable,
    Directions,
    Allocation,
    Steps,
    Depth,
}
impl From<Issue> for Failure {
    fn from(i: Issue) -> Self {
        Self::Domain(i)
    }
}
pub type Result<T> = std::result::Result<T, Failure>;
#[derive(Clone, Debug)]
pub struct ChangeReceipt {
    pub path: String,
    pub entries: usize,
    pub persistence: Persistence,
}
#[derive(Clone, Copy, Debug)]
pub enum Change {
    Create,
    CreateParents,
    RemoveFile,
    RemoveEmpty,
    RemoveTree,
    Move,
}

/// Bounds every retained host buffer and visit before the runtime publishes it.
/// The caller admits these bytes in its scratch budget and debits used steps.
pub struct Budget<'a> {
    pub maximum_entries: usize,
    pub maximum_bytes: usize,
    pub maximum_steps: usize,
    pub entries: usize,
    pub bytes: usize,
    /// Shared resource table capacity admitted by this call and retained by the host.
    pub retained_metadata: usize,
    pub steps: usize,
    pub cancellation: &'a Cancellation,
    pub active: Vec<Arc<AtomicBool>>,
}
impl Budget<'_> {
    pub fn visit(&mut self, n: usize) -> Result<()> {
        if self.active.iter().any(|v| !v.load(Ordering::Acquire)) {
            return Err(Issue::Denied.into());
        }
        if self.cancellation.is_cancelled() {
            return Err(Issue::Interrupted(Progress {
                completed: 0,
                uncertain: false,
            })
            .into());
        }
        self.steps = self
            .steps
            .checked_add(n)
            .filter(|n| *n <= self.maximum_steps)
            .ok_or(Failure::Steps)?;
        Ok(())
    }
    pub fn hold(&mut self, n: usize) -> Result<()> {
        self.bytes = self
            .bytes
            .checked_add(n)
            .filter(|n| *n <= self.maximum_bytes)
            .ok_or(Failure::Allocation)?;
        Ok(())
    }
    pub fn entry(&mut self) -> Result<()> {
        self.visit(1)?;
        self.entries = self
            .entries
            .checked_add(1)
            .filter(|n| *n <= self.maximum_entries)
            .ok_or(Issue::TooManyEntries)?;
        Ok(())
    }
    pub fn copy(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        self.visit(bytes.len())?;
        self.hold(bytes.len())?;
        let mut v = Vec::new();
        v.try_reserve_exact(bytes.len())
            .map_err(|_| Failure::Allocation)?;
        v.extend_from_slice(bytes);
        Ok(v)
    }
    pub fn push<T>(&mut self, v: &mut Vec<T>, value: T) -> Result<()> {
        if v.len() == v.capacity() {
            let width = std::mem::size_of::<T>();
            let next = v
                .capacity()
                .checked_mul(2)
                .map(|n| n.max(4))
                .ok_or(Failure::Allocation)?;
            let bytes = next.checked_mul(width).ok_or(Failure::Allocation)?;
            let old = v.capacity().checked_mul(width).ok_or(Failure::Allocation)?;
            self.visit(v.len())?;
            self.hold(bytes)?;
            v.try_reserve_exact(next - v.len())
                .map_err(|_| Failure::Allocation)?;
            self.bytes = self.bytes.checked_sub(old).ok_or(Failure::Allocation)?;
        }
        v.push(value);
        Ok(())
    }
    pub fn parent(&mut self, parts: &[Vec<u8>]) -> Result<Vec<Vec<u8>>> {
        let mut v = Vec::new();
        for p in parts {
            let p = self.copy(p)?;
            self.push(&mut v, p)?;
        }
        Ok(v)
    }
    pub fn compare(&mut self, a: &[u8], z: &[u8]) -> Result<std::cmp::Ordering> {
        for (a, z) in a.iter().zip(z) {
            self.visit(1)?;
            if a != z {
                return Ok(a.cmp(z));
            }
        }
        self.visit(1)?;
        Ok(a.len().cmp(&z.len()))
    }
    pub fn sort<T>(
        &mut self,
        items: &mut [T],
        mut cmp: impl FnMut(&T, &T, &mut Self) -> Result<std::cmp::Ordering>,
    ) -> Result<()> {
        fn sift<'a, T>(
            b: &mut Budget<'a>,
            items: &mut [T],
            mut root: usize,
            end: usize,
            cmp: &mut impl FnMut(&T, &T, &mut Budget<'a>) -> Result<std::cmp::Ordering>,
        ) -> Result<()> {
            while root < end / 2 {
                let left = 2 * root + 1;
                let mut child = left;
                if left + 1 < end && cmp(&items[left], &items[left + 1], b)?.is_lt() {
                    child = left + 1;
                }
                if !cmp(&items[root], &items[child], b)?.is_lt() {
                    break;
                }
                items.swap(root, child);
                root = child;
            }
            Ok(())
        }
        for root in (0..items.len() / 2).rev() {
            sift(self, items, root, items.len(), &mut cmp)?;
        }
        for end in (1..items.len()).rev() {
            items.swap(0, end);
            sift(self, items, 0, end, &mut cmp)?;
        }
        Ok(())
    }
    pub fn order(&mut self, items: &mut [Item]) -> Result<()> {
        self.sort(items, |a, z, b| b.compare(&a.name, &z.name))
    }
    pub fn postorder(&mut self, items: &mut [Item]) -> Result<()> {
        self.sort(items, |a, z, b| {
            let mut a = a.parent.iter().chain(std::iter::once(&a.name));
            let mut z = z.parent.iter().chain(std::iter::once(&z.name));
            loop {
                match (a.next(), z.next()) {
                    (Some(a), Some(z)) => {
                        let order = b.compare(a, z)?;
                        if !order.is_eq() {
                            return Ok(order);
                        }
                    }
                    (None, None) => return Ok(std::cmp::Ordering::Equal),
                    (None, Some(_)) => return Ok(std::cmp::Ordering::Greater),
                    (Some(_), None) => return Ok(std::cmp::Ordering::Less),
                }
            }
        })
    }
}

pub fn path(text: &str) -> Result<&str> {
    if text.is_empty() {
        return Ok(text);
    }
    if text.len() > 4096
        || text.starts_with('/')
        || text.contains(['\0', '\\', ':'])
        || text.split('/').count() > 128
        || text
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(Issue::Denied.into());
    }
    Ok(text)
}
pub fn name(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= 1024
        && bytes != b"."
        && bytes != b".."
        && !bytes.contains(&0)
        && !bytes.contains(&b'/')
}

/// The storage path that a checked grant-relative path names under a grant's scope, or
/// `None` when it lies outside. A whole tree keeps every path; a folder's own entries keep
/// paths of at most one part; an exact file is named by its root path or by its own name,
/// so a program written for a folder and a fixed file name also works with that one file.
pub(crate) fn scoped<'p>(
    policy: &Policy,
    exact: Option<&str>,
    path: &'p str,
) -> Option<std::borrow::Cow<'p, str>> {
    match policy.scope {
        Scope::Tree => Some(std::borrow::Cow::Borrowed(path)),
        Scope::Direct => (!path.contains('/')).then_some(std::borrow::Cow::Borrowed(path)),
        Scope::Exact => match exact {
            Some(name) if path.is_empty() || path == name => {
                Some(std::borrow::Cow::Owned(name.to_owned()))
            }
            _ => None,
        },
    }
}

impl Host {
    pub fn file_policy(&self, grant: Grant, kind: Kind) -> Result<Policy> {
        let entry = self.entry(grant, kind).map_err(|_| Issue::Denied)?;
        Ok(entry.request.file_policy.unwrap_or_default())
    }
    /// The storage path `path` names under the grant's scope, once the grant is known to
    /// allow `action`. A path outside the scope, or an action the grant lacks, is `Denied`.
    pub(crate) fn scoped_path(
        &self,
        grant: Grant,
        kind: Kind,
        action: Actions,
        path: &str,
    ) -> Result<String> {
        let entry = self.entry(grant, kind).map_err(|_| Issue::Denied)?;
        let policy = entry.request.file_policy.unwrap_or_default();
        if !policy.actions.contains(action) {
            return Err(Issue::Denied.into());
        }
        scoped(&policy, entry.exact.as_deref(), path)
            .map(std::borrow::Cow::into_owned)
            .ok_or_else(|| Issue::Denied.into())
    }
    pub fn file_active(&self, grant: Grant, kind: Kind) -> Result<Vec<Arc<AtomicBool>>> {
        let e = self.entry(grant, kind).map_err(|_| Issue::Denied)?;
        let mut flags = Vec::new();
        flags
            .try_reserve_exact(e.lineage.len())
            .map_err(|_| Failure::Allocation)?;
        flags.extend(e.lineage.iter().cloned());
        Ok(flags)
    }
}

impl Host {
    pub fn file_info(&self, grant: Grant, path: &str, b: &mut Budget<'_>) -> Result<Info> {
        let policy = self.file_policy(grant, Kind::FileRead)?;
        let path = &self.scoped_path(grant, Kind::FileRead, Actions::INSPECT, path)?;
        b.hold(256 * std::mem::size_of::<Arc<AtomicBool>>())?;
        b.active = self.file_active(grant, Kind::FileRead)?;
        b.maximum_entries = b.maximum_entries.min(policy.maximum_entries);
        b.visit(path.len().checked_add(1).ok_or(Failure::Steps)?)?;
        let entry = self
            .entry(grant, Kind::FileRead)
            .map_err(|_| Issue::Denied)?;
        let ticket = self.file_guard(b.cancellation)?;
        let result = match &entry.storage {
            Storage::Real(root) => crate::files_unix::metadata(root, path, b),
            Storage::Memory(files, root) => {
                crate::files_memory::metadata(files, &self.file_nodes, root, path, b)
            }
            Storage::None => Err(Issue::Denied.into()),
        };
        ticket.settle();
        result
    }
    pub fn file_listing(
        &self,
        grant: Grant,
        path: &str,
        depth: usize,
        b: &mut Budget<'_>,
    ) -> Result<Vec<Item>> {
        let policy = self.file_policy(grant, Kind::FileRead)?;
        // A folder's own entries cover one level below the root and nothing beneath.
        let depth = match policy.scope {
            Scope::Direct if !path.is_empty() => return Err(Issue::Denied.into()),
            Scope::Direct => depth.min(1),
            _ => depth,
        };
        let path = &self.scoped_path(grant, Kind::FileRead, Actions::LIST, path)?;
        b.hold(256 * std::mem::size_of::<Arc<AtomicBool>>())?;
        b.active = self.file_active(grant, Kind::FileRead)?;
        b.maximum_entries = b.maximum_entries.min(policy.maximum_entries);
        b.visit(path.len().checked_add(1).ok_or(Failure::Steps)?)?;
        let entry = self
            .entry(grant, Kind::FileRead)
            .map_err(|_| Issue::Denied)?;
        let ticket = self.file_guard(b.cancellation)?;
        let result = match &entry.storage {
            Storage::Real(root) => crate::files_unix::listing(root, path, depth, b),
            Storage::Memory(files, root) => {
                crate::files_memory::listing(files, &self.file_nodes, root, path, depth, b)
            }
            Storage::None => Err(Issue::Denied.into()),
        };
        ticket.settle();
        result
    }
    pub fn file_change(
        &self,
        grant: Grant,
        path: &str,
        destination: Option<&str>,
        action: Change,
        b: &mut Budget<'_>,
    ) -> Result<ChangeReceipt> {
        let policy = self.file_policy(grant, Kind::FileWrite)?;
        let required = match action {
            Change::Create | Change::CreateParents => Actions::CREATE,
            Change::RemoveFile | Change::RemoveEmpty | Change::RemoveTree => Actions::REMOVE,
            Change::Move => Actions::RENAME,
        };
        let path = &self.scoped_path(grant, Kind::FileWrite, required, path)?;
        let destination = match destination {
            Some(destination) => {
                Some(self.scoped_path(grant, Kind::FileWrite, required, destination)?)
            }
            None => None,
        };
        let destination = destination.as_deref();
        b.hold(256 * std::mem::size_of::<Arc<AtomicBool>>())?;
        b.active = self.file_active(grant, Kind::FileWrite)?;
        b.maximum_entries = b.maximum_entries.min(policy.maximum_entries);
        b.visit(path.len().checked_add(1).ok_or(Failure::Steps)?)?;
        let entry = self
            .entry(grant, Kind::FileWrite)
            .map_err(|_| Issue::Denied)?;
        let ticket = self.file_guard(b.cancellation)?;
        let result = (|| {
            let leases = self
                .file_leases
                .lock()
                .map_err(|_| Issue::Other("namespace-lock"))?;
            leases.check(&entry.storage, path, None, b)?;
            if let Some(destination) = destination {
                leases.check(&entry.storage, destination, None, b)?;
            }
            match &entry.storage {
                Storage::Real(root) => crate::files_unix::change(
                    root,
                    path,
                    destination,
                    action,
                    entry.request.persistence,
                    b,
                ),
                Storage::Memory(files, root) => crate::files_memory::change(
                    files,
                    &self.file_nodes,
                    root,
                    path,
                    destination,
                    action,
                    entry.request.persistence,
                    b,
                ),
                Storage::None => Err(Issue::Denied.into()),
            }
        })();
        ticket.settle();
        result
    }
    pub fn narrow_file(&mut self, grant: Grant, path: &str, kind: Kind) -> Result<Grant> {
        let cancellation = Cancellation::default();
        let mut budget = Budget {
            maximum_entries: usize::MAX,
            maximum_bytes: 16 << 20,
            maximum_steps: 1_000_000,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &cancellation,
            active: Vec::new(),
        };
        self.narrow_file_bounded(grant, path, kind, &mut budget)
    }
    pub fn narrow_file_bounded(
        &mut self,
        grant: Grant,
        path: &str,
        kind: Kind,
        b: &mut Budget<'_>,
    ) -> Result<Grant> {
        self.narrow_file_with(grant, Narrowing::Folder(path), kind, b)
    }
    /// A new grant holding less than `grant`: a folder beneath a whole tree, one file, fewer
    /// actions or a smaller total. It shares the grant's revocation and totals. Asking for
    /// anything the grant does not hold is `Denied`, never quietly reduced.
    pub fn narrow_file_with(
        &mut self,
        grant: Grant,
        narrowing: Narrowing<'_>,
        kind: Kind,
        b: &mut Budget<'_>,
    ) -> Result<Grant> {
        let held = self.file_policy(grant, kind)?;
        let path = match narrowing {
            Narrowing::Folder(path) | Narrowing::File(path) => {
                self::path(path)?;
                path
            }
            Narrowing::Actions(_) | Narrowing::Total(_) => "",
        };
        match narrowing {
            // Only a whole tree has folders beneath its root to narrow to.
            Narrowing::Folder(_) if held.scope != Scope::Tree => return Err(Issue::Denied.into()),
            // A folder's own entries reach no deeper than one name.
            Narrowing::File(path)
                if held.scope == Scope::Exact
                    || held.scope == Scope::Direct && path.contains('/') =>
            {
                return Err(Issue::Denied.into());
            }
            Narrowing::Actions(actions) if !held.actions.contains(actions) => {
                return Err(Issue::Denied.into());
            }
            _ => {}
        }
        b.hold(4096)?;
        b.active = self.file_active(grant, kind)?;
        b.visit(path.len() + 1)?;
        let (index, generation) = self.vacant_slot().ok_or(Failure::GrantLimit {
            resource: "live grants",
            limit: crate::MAXIMUM_LIVE_GRANTS,
        })?;
        let ticket = self.file_guard(b.cancellation)?;
        let result = (|| {
            let _namespace = self
                .file_leases
                .lock()
                .map_err(|_| Issue::Other("namespace-lock"))?;
            let e = self.entry(grant, kind).map_err(|_| Issue::Denied)?;
            if e.lineage.len() > crate::MAXIMUM_NARROWINGS {
                return Err(Failure::GrantLimit {
                    resource: "grant lineage depth",
                    limit: crate::MAXIMUM_NARROWINGS,
                });
            }
            let root_bytes = e.request.root.as_ref().map_or(0, |p| p.as_os_str().len());
            b.hold(
                root_bytes
                    .checked_add(path.len())
                    .and_then(|n| n.checked_mul(4))
                    .and_then(|n| n.checked_add(e.request.name.len().checked_mul(2)?))
                    .ok_or(Failure::Allocation)?,
            )?;
            let mut request = e.request.clone();
            request.name = format!("{}#{}", request.name, self.narrowings);
            let mut policy = held;
            let mut exact = e.exact.clone();
            let mut read_totals = e.read_totals.clone();
            let mut write_limits = e.write_limits.clone();
            let storage = match narrowing {
                Narrowing::Folder(path) => {
                    request.root = Some(request.root.unwrap_or_default().join(path));
                    self.folder_storage(&e.storage, path, b)?
                }
                Narrowing::File(path) => {
                    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                    let found = match &e.storage {
                        Storage::Real(root) => crate::files_unix::metadata(root, path, b),
                        Storage::Memory(files, root) => {
                            crate::files_memory::metadata(files, &self.file_nodes, root, path, b)
                        }
                        Storage::None => return Err(Issue::Denied.into()),
                    };
                    match (found, kind) {
                        (Ok(info), _) if info.kind == EntryKind::Directory => {
                            return Err(Issue::IsADirectory.into());
                        }
                        (Ok(info), _) if info.kind != EntryKind::File => {
                            return Err(Issue::Denied.into());
                        }
                        (Ok(_), _) => {}
                        // A write grant may create the file it names.
                        (Err(Failure::Domain(Issue::Missing)), Kind::FileWrite) => {}
                        (Err(failure), _) => return Err(failure),
                    }
                    request.root = Some(request.root.unwrap_or_default().join(path));
                    policy.scope = Scope::Exact;
                    policy.actions = policy.actions.intersection(if kind == Kind::FileRead {
                        Actions::READ.union(Actions::INSPECT)
                    } else {
                        Actions::CREATE
                            .union(Actions::REPLACE)
                            .union(Actions::REMOVE)
                    });
                    exact = Some(name.to_owned());
                    if folder.is_empty() {
                        duplicate(&e.storage)?
                    } else {
                        self.folder_storage(&e.storage, folder, b)?
                    }
                }
                Narrowing::Actions(actions) => {
                    policy.actions = actions;
                    duplicate(&e.storage)?
                }
                Narrowing::Total(total) => {
                    if kind == Kind::FileRead {
                        read_totals = read_totals.with_total(total, None).ok_or(Issue::Denied)?;
                    } else {
                        write_limits = write_limits
                            .with_total(total, Some(e.request.maximum as u64))
                            .ok_or(Issue::Denied)?;
                    }
                    duplicate(&e.storage)?
                }
            };
            request.file_policy = Some(policy);
            let written = e.written.clone();
            let mut lineage = e.lineage.clone();
            let active = Arc::new(AtomicBool::new(true));
            lineage.push(active.clone());
            let entry = Entry {
                request,
                generation,
                active,
                storage,
                cells: Arc::new(AtomicUsize::new(0)),
                lineage,
                narrowed: true,
                released: false,
                reclaimed: false,
                deadline: e.deadline,
                written,
                read_totals,
                write_limits,
                exact,
                file_resource_grant: Arc::default(),
                console: None,
            };
            if index == self.entries.len() {
                // The host registry is shared metadata: admit its old/new capacity.
                b.hold(
                    self.entries
                        .capacity()
                        .checked_mul(std::mem::size_of::<Entry>())
                        .ok_or(Failure::Allocation)?,
                )?;
                b.push(&mut self.entries, entry)?;
            } else {
                crate::registry::place(&mut self.entries, &mut self.free, index, entry);
            }
            self.narrowings += 1;
            Ok(Grant {
                host: self.id,
                index,
                generation,
            })
        })();
        ticket.settle();
        result
    }
    /// The storage of an existing folder beneath `storage`.
    fn folder_storage(&self, storage: &Storage, path: &str, b: &mut Budget<'_>) -> Result<Storage> {
        Ok(match storage {
            Storage::Real(root) => Storage::Real(crate::files_unix::directory(root, path)?),
            Storage::Memory(files, root) => {
                if crate::files_memory::metadata(files, &self.file_nodes, root, path, b)?.kind
                    != EntryKind::Directory
                {
                    return Err(Issue::NotADirectory.into());
                }
                let root = crate::files_memory::budgeted_root(root, b)?;
                let path =
                    crate::files_memory::join_path(&root, std::iter::once(path.as_bytes()), b)?;
                let captured = self
                    .file_nodes
                    .lock()
                    .map_err(|_| Issue::Other("memory-lock"))?
                    .bounded_root(path, b)?;
                Storage::Memory(files.clone(), captured)
            }
            Storage::None => return Err(Issue::Denied.into()),
        })
    }
}

/// What a file narrowing keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Narrowing<'a> {
    /// A folder beneath a whole-tree grant.
    Folder(&'a str),
    /// One file in the grant's folder or tree; for writing it may not exist yet.
    File(&'a str),
    /// Exactly these actions, each already held.
    Actions(Actions),
    /// A cumulative byte total, no larger than any total the grant already has.
    Total(u64),
}

/// Another handle on the same storage, for a narrowing over the same files.
fn duplicate(storage: &Storage) -> Result<Storage> {
    Ok(match storage {
        Storage::Real(root) => {
            Storage::Real(root.try_clone().map_err(|_| Issue::Other("descriptor"))?)
        }
        Storage::Memory(files, root) => Storage::Memory(files.clone(), root.clone()),
        Storage::None => Storage::None,
    })
}

pub(super) fn partial(f: Failure, count: usize) -> Failure {
    if count == 0 {
        return f;
    }
    let progress = Progress {
        completed: count,
        uncertain: false,
    };
    match f {
        // Registry bounds stop a narrowing, which makes no namespace change.
        Failure::GrantLimit { .. } => f,
        Failure::Directions => Failure::ExecutionProgress {
            fault: ExecutionLimit::Directions,
            progress,
        },
        Failure::GuardUnavailable => Failure::ExecutionProgress {
            fault: ExecutionLimit::GuardUnavailable,
            progress,
        },
        Failure::Allocation => Failure::ExecutionProgress {
            fault: ExecutionLimit::Allocation,
            progress,
        },
        Failure::Steps => Failure::ExecutionProgress {
            fault: ExecutionLimit::Steps,
            progress,
        },
        Failure::Depth => Failure::ExecutionProgress {
            fault: ExecutionLimit::Depth,
            progress,
        },
        Failure::Domain(Issue::Interrupted(p)) => Failure::Domain(Issue::Interrupted(Progress {
            completed: count.saturating_add(p.completed),
            uncertain: p.uncertain,
        })),
        Failure::Domain(_) => Failure::Domain(Issue::Interrupted(progress)),
        f @ Failure::ExecutionProgress { .. } => f,
    }
}

impl Host {
    pub(crate) fn file_table_grant(
        &self,
        grant: Grant,
        kind: Kind,
    ) -> Result<extensions::GrantRef> {
        let entry = self.entry(grant, kind).map_err(|_| Issue::Denied)?;
        let mut cached = entry
            .file_resource_grant
            .lock()
            .map_err(|_| Issue::Other("grant-lock"))?;
        if let Some(grant) = *cached {
            return Ok(grant);
        }
        let flags = self.file_active(grant, kind)?;
        let mut table = self.table().map_err(|_| Issue::Other("resource-table"))?;
        let value = table
            .issue_grant(kind.source())
            .map_err(|_| Issue::Denied)?;
        table.bind_active(value, flags).map_err(|_| Issue::Denied)?;
        *cached = Some(value);
        Ok(value)
    }
}

impl Host {
    pub(crate) fn file_guard(
        &self,
        cancellation: &Cancellation,
    ) -> Result<crate::process_guard::Ticket> {
        let (guard, grace) = match self.io_work() {
            Some(policy) => (policy.process_guard.clone(), policy.cleanup_grace),
            None => (
                crate::process_guard::ProcessGuard::local()
                    .map_err(|_| Failure::GuardUnavailable)?,
                crate::RELEASE_CLEANUP_GRACE,
            ),
        };
        let ticket = guard
            .reserve(grace)
            .map_err(|_| Failure::GuardUnavailable)?;
        ticket.observe(cancellation);
        Ok(ticket)
    }
}

/// Domain interface exposed only through registered temporary resource drivers.
pub trait TemporaryDriver {
    fn path(&self, budget: &mut Budget<'_>) -> Result<String>;
    fn finish(
        &mut self,
        requested: Option<Grant>,
        progress: &mut Progress,
    ) -> Result<ChangeReceipt>;
}
impl Host {
    /// A publication failure has no public owner; settle through the driver's
    /// reserved cleanup authority immediately, without acquiring a new ticket.
    pub fn discard_file_resource(&self, token: extensions::ResourceRef, task: extensions::TaskId) {
        if let Ok(mut table) = self.table() {
            let _ = table.cancel(token, task);
        }
    }
}
