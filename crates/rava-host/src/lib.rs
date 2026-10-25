//! Host-owned grant lifetimes, deterministic adapters and explicit launch selection.
#![deny(unsafe_code)]
pub mod configuration_inputs;
mod environment;
pub use environment::{EnvironmentLookup, EnvironmentRequest, EnvironmentValue};
mod io_work;
pub use io_work::{
    Deadline, DeadlineIssue, EffectiveWait, IOWorkPolicy, MAX_WAIT_NANOSECONDS,
    RELEASE_CLEANUP_GRACE, Wait, WaitIssue,
};
pub mod error;
pub mod evidence;
pub mod extensions;
pub mod hashing;
pub mod io;
pub mod process_guard;
pub mod security;
pub mod work;
use error::GrantState;
pub use error::HostError;
use rava_services::configuration::ConfigError;
use rava_source::diagnostic::{FactValue, Reason};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
pub mod console;
mod console_unix;
pub mod files;
mod files_io;
mod files_lease;
mod files_memory;
mod files_stage;
mod files_temporary;
mod files_unix;
pub mod intelligence;
mod ledger;
mod mail;
mod narrowing;
pub use narrowing::NarrowingIssue;
pub mod database;
pub mod database_policy;
pub mod http_client;
pub mod http_policy;
pub mod http_server;
pub mod http_server_policy;
pub mod native_build;
pub mod policy;
pub mod providers;
mod registry;
pub use registry::{MAXIMUM_LIVE_GRANTS, MAXIMUM_NARROWINGS};
mod smtp;
pub mod source_files;
mod streams;
pub mod tasks;
pub mod test_capsule;
pub mod test_process;
pub mod time;
pub mod toml_locations;
pub mod transport;
mod unix;
pub use streams::{PullIssue, StreamToken};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    TaskAuthority,
    ProviderGrant,
    ApplicationUrls,
    FileRead,
    FileWrite,
    State,
    Clock,
    Console,
    /// A selected environment snapshot (`Rava.Environment`, language 0.0.2).
    Environment,
    /// `Rava.Security`'s grants (language 0.0.2).
    Entropy,
    Secret,
    SecretExport,
    /// `Rava.HttpClient`'s grant (language 0.0.2): origins, methods, paths and addresses.
    HttpClient,
    /// A bounded HTTP listener and dispatcher.
    HttpServer,
    /// `Rava.Database`'s grant (language 0.0.2): a folder of database files and their rights.
    Database,
}
impl Kind {
    pub fn source(self) -> &'static str {
        match self {
            Self::TaskAuthority => "TaskAuthority",
            Self::ProviderGrant => "ProviderGrant",
            Self::ApplicationUrls => "ApplicationUrls",
            Self::FileRead => "FileRead",
            Self::FileWrite => "FileWrite",
            Self::State => "State",
            Self::Clock => "Clock",
            Self::Console => "Console",
            Self::Environment => "Rava.Environment.EnvironmentGrant",
            Self::Entropy => "Rava.Security.EntropyGrant",
            Self::Secret => "Rava.Security.SecretGrant",
            Self::SecretExport => "Rava.Security.SecretExportGrant",
            Self::HttpClient => "Rava.HttpClient.HttpGrant",
            Self::HttpServer => "Rava.HttpServer.HttpListener",
            Self::Database => "Rava.Database.DatabaseGrant",
        }
    }
    /// The grant kind behind a host kind that an extension registers; the
    /// built-in kinds keep their own manifest spellings.
    pub fn registered(host_kind: &str) -> Option<Self> {
        match host_kind {
            "file-read" => Some(Self::FileRead),
            "file-write" => Some(Self::FileWrite),
            "console" => Some(Self::Console),
            "environment" => Some(Self::Environment),
            "entropy" => Some(Self::Entropy),
            "secret" => Some(Self::Secret),
            "secret-export" => Some(Self::SecretExport),
            "http-client" => Some(Self::HttpClient),
            "http-server" => Some(Self::HttpServer),
            "database" => Some(Self::Database),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Persistence {
    Accepted,
    Written,
    Durable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    host: u64,
    index: usize,
    generation: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub file_policy: Option<files::Policy>,
    pub provider: Option<rava_services::provider::ProviderRequest>,
    pub name: String,
    pub kind: Kind,
    pub root: Option<PathBuf>,
    pub maximum: usize,
    pub persistence: Persistence,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub path: String,
    pub byte_count: usize,
    pub content_hash: String,
    pub persistence: Persistence,
    pub atomic: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteState {
    NoWrite,
    PartialWrite {
        byte_count: usize,
        content_hash: String,
    },
    CommitUnknown,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadIssue {
    Missing,
    Denied,
    TooLarge,
    InvalidPath,
    Interrupted(Vec<u8>),
    Other(&'static str),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteIssue {
    Denied,
    AlreadyExists,
    Conflict,
    TooLarge,
    UnsupportedGuarantee,
    Interrupted(WriteState),
    Other(&'static str),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    ReadAfter(usize),
    WriteAfter(usize),
    BeforePublish,
    AfterPublish,
    SyncFile,
    SyncDirectory,
    Close,
}
type MemoryFiles = Arc<Mutex<BTreeMap<PathBuf, Arc<Vec<u8>>>>>;
#[derive(Debug)]
enum Storage {
    Memory(MemoryFiles, files_memory::Root),
    Real(std::fs::File),
    None,
}
#[derive(Debug)]
struct Entry {
    request: Request,
    generation: u64,
    active: Arc<AtomicBool>,
    storage: Storage,
    cells: Arc<AtomicUsize>,
    /// The revocation flags of the entry's ancestors, root first, then its own (`active`).
    /// Revoking any of them revokes the entry, whether or not the ancestor's slot was reclaimed.
    lineage: Vec<Arc<AtomicBool>>,
    /// Created by narrowing: reclaimed once the runtime releases it and nothing uses it.
    narrowed: bool,
    /// The runtime holds no value of this grant.
    released: bool,
    /// The slot was given back; its next entry has the next generation.
    reclaimed: bool,
    /// The host monotonic reading at which the grant's lifetime ends; narrowings inherit it.
    deadline: Option<u64>,
    written: Arc<Mutex<usize>>,
    /// Totals narrowings added to a write or console grant's own `maximum`.
    write_limits: ledger::Ledgers,
    /// A file-read grant's read totals: the launch policy's, then each narrowing's.
    read_totals: ledger::Ledgers,
    /// An exact-file grant's file name; its storage is the file's folder.
    exact: Option<String>,
    file_resource_grant: Arc<Mutex<Option<extensions::GrantRef>>>,
    /// A launch policy console grant's actions; legacy console grants and other kinds hold none.
    console: Option<console::ConsoleActions>,
}
#[derive(Debug)]
pub struct Host {
    task_authorities: BTreeMap<usize, Arc<tasks::TaskAuthority>>,
    providers: providers::Providers,
    streams: BTreeMap<u64, streams::Input>,
    next_stream: u64,
    files: MemoryFiles,
    file_nodes: files_memory::Nodes,
    file_leases: files_lease::Shared,
    console: console::ConsoleState,
    id: u64,
    entries: Vec<Entry>,
    /// Reclaimed slots, reused before the table grows.
    free: Vec<usize>,
    /// Narrowings so far, which name narrowed entries uniquely.
    narrowings: u64,
    /// The optional entry labels this launch left without a grant; each receives `absent`.
    absent_entry: BTreeSet<String>,
    fault: Option<Fault>,
    clock: Option<i128>,
    test: bool,
    memory: bool,
    /// Environment grants' captured snapshots, by grant entry.
    environments: BTreeMap<usize, Arc<environment::Snapshot>>,
    /// A test host's fixed monotonic reading.
    monotonic: Arc<Mutex<Option<u64>>>,
    /// The launcher's I/O and work policy, shared with task hosts.
    io_work: Option<Arc<IOWorkPolicy>>,
    /// Extension resources (readers and writers), shared with task hosts.
    resources: Option<Arc<Mutex<extensions::ExtensionResources>>>,
    /// The test registration's grant, on test hosts that installed it.
    test_io: Option<Arc<io::TestIo>>,
    /// `Rava.Security`'s grants, slots and quotas, shared with task hosts.
    security: Option<Arc<Mutex<security::Authority>>>,
    /// HTTP client grants, the launch's protected destinations and the shared executor.
    http: http_client::HttpClients,
    http_servers: http_server::HttpServers,
    /// Database grants and their policies.
    databases: database::Databases,
}
static HOST_ID: AtomicU64 = AtomicU64::new(1);
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn relative(path: &str) -> Result<String, ReadIssue> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains(['\0', '\\', ':'])
        || path.len() > 4096
        || path.split('/').count() > 128
        || path.split('/').any(|p| p == "..")
    {
        return Err(ReadIssue::InvalidPath);
    }
    let value = path
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect::<Vec<_>>()
        .join("/");
    if value.is_empty() {
        Err(ReadIssue::InvalidPath)
    } else {
        Ok(value)
    }
}

impl Host {
    /// The storage path for a whole-file read or save under the grant's scope. An exact-file
    /// grant names its file by the root path, so an empty path is accepted there; elsewhere
    /// paths are normalized as before. Outside the scope, or without `action`, it is `Denied`.
    pub(crate) fn scoped_whole(
        &self,
        g: Grant,
        kind: Kind,
        action: files::Actions,
        path: &str,
    ) -> Result<String, ReadIssue> {
        let policy = self
            .entry(g, kind)
            .ok()
            .and_then(|e| e.request.file_policy)
            .unwrap_or_default();
        let normalized = if path.is_empty() && policy.scope == files::Scope::Exact {
            String::new()
        } else {
            relative(path)?
        };
        let entry = self.entry(g, kind).map_err(|_| ReadIssue::Denied)?;
        if !policy.actions.contains(action) {
            return Err(ReadIssue::Denied);
        }
        files::scoped(&policy, entry.exact.as_deref(), &normalized)
            .map(std::borrow::Cow::into_owned)
            .ok_or(ReadIssue::Denied)
    }
    /// The bytes a grant's read totals still allow, or `usize::MAX` without a total.
    pub(crate) fn read_allowance(&self, g: Grant) -> Result<usize, ReadIssue> {
        let entry = self
            .entry(g, Kind::FileRead)
            .map_err(|_| ReadIssue::Denied)?;
        Ok(usize::try_from(entry.read_totals.available()).unwrap_or(usize::MAX))
    }
    /// Charges bytes delivered by a read against every read total of the grant's lineage.
    pub(crate) fn charge_read(&self, g: Grant, count: usize) -> Result<(), ReadIssue> {
        let entry = self
            .entry(g, Kind::FileRead)
            .map_err(|_| ReadIssue::Denied)?;
        if entry.read_totals.charge(count as u64) {
            Ok(())
        } else {
            Err(ReadIssue::TooLarge)
        }
    }
}
impl Host {
    pub fn real() -> Self {
        let id = HOST_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            task_authorities: BTreeMap::new(),
            providers: providers::Providers::new(false),
            streams: Default::default(),
            next_stream: 1,
            files: Arc::default(),
            file_nodes: Arc::default(),
            file_leases: Arc::default(),
            id,
            entries: vec![],
            free: vec![],
            narrowings: 0,
            absent_entry: BTreeSet::new(),
            fault: None,
            clock: None,
            test: false,
            memory: false,
            environments: BTreeMap::new(),
            monotonic: Arc::new(Mutex::new(None)),
            io_work: None,
            resources: Some(Arc::new(Mutex::new(extensions::ExtensionResources::new(
                id,
                rava_source::extensions::registered(),
            )))),
            test_io: None,
            security: None,
            http: http_client::HttpClients::default(),
            http_servers: http_server::HttpServers::default(),
            databases: database::Databases::default(),
            console: console::ConsoleState::real(),
        }
    }
    pub fn memory() -> Self {
        Self {
            test: true,
            memory: true,
            console: console::ConsoleState::memory(),
            providers: providers::Providers::new(true),
            ..Self::real()
        }
    }
    /// Descriptor-backed adapter with explicit deterministic fault injection.
    pub fn real_for_tests() -> Self {
        Self {
            test: true,
            ..Self::real()
        }
    }
    pub fn inject(&mut self, fault: Fault) -> Result<(), HostError> {
        if !self.test {
            return Err(HostError::state(
                "inject fault",
                "the host is running normally",
                "Create an explicit test host before injecting faults.",
            ));
        }
        self.fault = Some(fault);
        Ok(())
    }
    pub fn set_clock(&mut self, nanos: Option<i128>) -> Result<(), HostError> {
        if !self.test {
            return Err(HostError::state(
                "set fixed clock",
                "the host uses the system clock",
                "Create an explicit test host before selecting a fixed clock.",
            ));
        }
        self.clock = nanos;
        Ok(())
    }
    /// Register a grant. Environment grants carry selected names and come
    /// through `environment_grant` or `install_selections` instead.
    pub fn grant(&mut self, request: Request) -> Result<Grant, HostError> {
        if request.kind == Kind::Environment {
            return Err(HostError::request(
                &request.name,
                "names",
                "An environment grant needs its selected names.",
            ));
        }
        self.grant_entry(request)
    }
    fn grant_entry(&mut self, mut request: Request) -> Result<Grant, HostError> {
        if matches!(request.kind, Kind::FileRead | Kind::FileWrite) {
            request
                .file_policy
                .get_or_insert_with(files::Policy::default);
        }
        if let Some((index, e)) = self.entries.iter().enumerate().find(|(index, e)| {
            e.request.name == request.name
                && !e.reclaimed
                && e.active.load(Ordering::Acquire)
                && self
                    .providers
                    .states
                    .get(index)
                    .is_none_or(|state| !state.revoked.is_cancelled())
        }) {
            if e.request != request {
                let mut error = HostError::request(
                    &request.name,
                    "request",
                    "An active grant name must retain the same kind, bounds, root, persistence and provider configuration.",
                );
                let changed: Vec<String> = [
                    ("kind", e.request.kind != request.kind),
                    ("maximum", e.request.maximum != request.maximum),
                    ("root", e.request.root != request.root),
                    ("persistence", e.request.persistence != request.persistence),
                    ("provider", e.request.provider != request.provider),
                    ("file policy", e.request.file_policy != request.file_policy),
                ]
                .into_iter()
                .filter(|(_, differs)| *differs)
                .map(|(field, _)| field.into())
                .collect();
                error.fact(FactValue::Alternatives {
                    namespace: "changed grant field".into(),
                    owner: Some(request.name.clone()),
                    names: changed,
                });
                return Err(error);
            }
            return Ok(Grant {
                host: self.id,
                index,
                generation: e.generation,
            });
        }
        if request.file_policy.is_some_and(|p| p.maximum_entries == 0)
            || request.file_policy.is_some()
                && !matches!(request.kind, Kind::FileRead | Kind::FileWrite)
            || request.kind == Kind::FileRead
                && request
                    .file_policy
                    .is_some_and(|p| p.actions.contains(files::Actions::REMOVE))
            || request.kind == Kind::FileWrite
                && request.file_policy.is_some_and(|p| p.read_total.is_some())
        {
            return Err(HostError::request(
                &request.name,
                "file policy",
                "File policies require a file grant, a positive entry bound, FileWrite for removal and FileRead for a read total.",
            ));
        }
        // An exact-file grant stores the file's folder and admits only the file's name.
        let exact = match request.file_policy {
            Some(policy) if policy.scope == files::Scope::Exact => {
                let name = request
                    .root
                    .as_deref()
                    .and_then(Path::file_name)
                    .and_then(|name| name.to_str())
                    .filter(|name| files::name(name.as_bytes()))
                    .ok_or_else(|| {
                        HostError::request(
                            &request.name,
                            "root",
                            "An exact-file grant needs a file path whose last part is a UTF-8 file name.",
                        )
                    })?;
                Some(name.to_owned())
            }
            _ => None,
        };
        let storage_root = match (&exact, request.root.as_deref()) {
            (Some(_), Some(root)) => root.parent().map(Path::to_path_buf),
            (_, root) => root.map(Path::to_path_buf),
        };
        if request.kind == Kind::Console
            && (request.root.is_some() || request.persistence != Persistence::Written)
        {
            return Err(HostError::request(
                &request.name,
                "console",
                "Console uses a byte allowance, no root, and Written acceptance semantics.",
            ));
        }
        // A launch policy's write total of zero allows zero bytes; other bounds are positive.
        if request.maximum == 0 && !matches!(request.kind, Kind::FileWrite | Kind::Console) {
            return Err(
                ConfigError::bounds("maximum", 1, usize::MAX as u64, Some(0))
                    .at(&["grants".into(), request.name.clone()])
                    .into(),
            );
        }
        if request.kind == Kind::ApplicationUrls {
            let prefix = request
                .root
                .as_ref()
                .and_then(|p| p.to_str())
                .ok_or_else(|| {
                    HostError::requirement(
                        Reason::GrantRequest,
                        "create application URLs",
                        "The ApplicationUrls grant has no URL namespace.",
                        "Set its root to a valid UTF-8 application URL namespace.",
                    )
                })?;
            rava_format::markup::namespace(prefix).map_err(|_| {
                HostError::requirement(
                    Reason::GrantRequest,
                    "create application URLs",
                    "The ApplicationUrls namespace is invalid.",
                    "Use a namespace such as `/app/`: start and end with `/`, stay within the root, and omit whitespace, controls, backslashes, percent escapes, queries and fragments.",
                )
            })?;
            if request.maximum > 4096 {
                return Err(HostError::limit(
                    "create application URLs",
                    "URL bytes",
                    4096,
                    request.maximum,
                ));
            }
        }
        let provider = match (&request.provider, request.kind) {
            (Some(p), Kind::ProviderGrant)
                if p.maximum_bytes == request.maximum && request.root.is_none() =>
            {
                Some(self.providers.prepare(p.clone())?)
            }
            (None, Kind::ProviderGrant) | (Some(_), _) => {
                return Err(HostError::request(
                    &request.name,
                    "provider",
                    "ProviderGrant requires provider configuration, matching byte bounds and no filesystem root; other grant kinds cannot carry provider configuration.",
                ));
            }
            (None, _) => None,
        };
        let storage = match request.kind {
            Kind::FileRead | Kind::FileWrite => {
                if self.memory {
                    Storage::Memory(
                        Arc::clone(&self.files),
                        self.file_nodes
                            .lock()
                            .map_err(|_| {
                                HostError::internal("file root", "memory namespace poisoned")
                            })?
                            .root(storage_root.clone().unwrap_or_default()),
                    )
                } else {
                    Storage::Real(
                        unix::open_root(storage_root.as_deref().ok_or_else(|| {
                            HostError::request(
                                &request.name,
                                "root",
                                "A file grant needs an existing directory root.",
                            )
                        })?)
                        .map_err(|error| {
                            HostError::io("open the grant root", storage_root.as_deref(), &error)
                        })?,
                    )
                }
            }
            _ => Storage::None,
        };
        let (index, generation) = self.vacant_slot().ok_or_else(|| {
            HostError::limit(
                "register grant",
                "live grants",
                MAXIMUM_LIVE_GRANTS,
                MAXIMUM_LIVE_GRANTS + 1,
            )
        })?;
        if request.kind == Kind::TaskAuthority {
            if request.root.is_some() {
                return Err(HostError::request(
                    &request.name,
                    "root",
                    "TaskAuthority has a task bound and no filesystem root.",
                ));
            }
            self.task_authorities
                .insert(index, tasks::TaskAuthority::new(request.maximum)?);
        }
        if let Some(provider) = provider {
            self.providers.states.insert(index, provider);
        }
        let active = Arc::new(AtomicBool::new(true));
        // A launch policy's read total is the first ledger of the grant's read totals.
        let read_totals_root = request
            .file_policy
            .and_then(|policy| policy.read_total)
            .and_then(|total| ledger::Ledgers::default().with_total(total, None))
            .unwrap_or_default();
        self.place(
            index,
            Entry {
                request,
                generation,
                lineage: vec![active.clone()],
                active,
                storage,
                cells: Arc::new(AtomicUsize::new(0)),
                narrowed: false,
                released: false,
                reclaimed: false,
                deadline: None,
                written: Arc::default(),
                write_limits: ledger::Ledgers::default(),
                read_totals: read_totals_root,
                exact,
                file_resource_grant: Arc::default(),
                console: None,
            },
        );
        Ok(Grant {
            host: self.id,
            index,
            generation,
        })
    }
    pub fn application_urls(&self, g: Grant) -> Result<(&str, usize), HostError> {
        let e = self.entry(g, Kind::ApplicationUrls)?;
        Ok((
            e.request
                .root
                .as_ref()
                .and_then(|p| p.to_str())
                .ok_or_else(|| {
                    HostError::requirement(
                        Reason::GrantRequest,
                        "create application URLs",
                        "The ApplicationUrls grant has no URL namespace.",
                        "Set its root to a valid UTF-8 application URL namespace.",
                    )
                })?,
            e.request.maximum,
        ))
    }
    fn entry(&self, g: Grant, kind: Kind) -> Result<&Entry, HostError> {
        if g.host != self.id {
            return Err(HostError::grant(
                None,
                kind.source(),
                None,
                GrantState::ForeignHost,
            ));
        }
        let e = self
            .entries
            .get(g.index)
            .ok_or_else(|| HostError::grant(None, kind.source(), None, GrantState::Unknown))?;
        let state = if e.reclaimed || e.generation != g.generation {
            Some(GrantState::Stale)
        } else if e
            .deadline
            .is_some_and(|deadline| self.monotonic().is_none_or(|now| now >= deadline))
        {
            // An ended lifetime revokes the grant, so open resources stop as for revocation.
            e.active.store(false, Ordering::Release);
            Some(GrantState::Expired)
        } else if e.lineage.iter().any(|flag| !flag.load(Ordering::Acquire)) {
            Some(GrantState::Revoked)
        } else if e.request.kind != kind {
            Some(GrantState::WrongKind)
        } else if kind == Kind::ProviderGrant
            && self
                .providers
                .states
                .get(&g.index)
                .is_none_or(|p| p.revoked.is_cancelled())
        {
            Some(GrantState::ProviderRevoked)
        } else {
            None
        };
        if let Some(state) = state {
            return Err(HostError::grant(
                Some(&e.request.name),
                kind.source(),
                Some(e.request.kind.source()),
                state,
            ));
        }
        Ok(e)
    }
    pub fn validate(&self, g: Grant, kind: Kind) -> Result<(), HostError> {
        self.entry(g, kind).map(|_| ())
    }
    pub fn revoke(&mut self, g: Grant) -> Result<(), HostError> {
        self.entry(
            g,
            self.entries
                .get(g.index)
                .ok_or_else(|| {
                    HostError::grant(None, "a registered capability", None, GrantState::Unknown)
                })?
                .request
                .kind,
        )?;
        if let Some(state) = self.providers.states.get(&g.index) {
            state.revoked.cancel();
            if let Ok(mut secret) = state.secret.lock() {
                *secret = Ok(None);
            }
        }
        self.entries[g.index].active.store(false, Ordering::Release);
        if let Some(authority) = self.task_authorities.get(&g.index) {
            authority.revoke();
        }
        if self.entries[g.index].request.kind == Kind::Secret {
            self.revoke_security(g.index);
        }
        self.database_revoked(g.index);
        Ok(())
    }
    pub fn new_cell(&mut self, g: Grant) -> Result<(), HostError> {
        let e = self.entry(g, Kind::State)?;
        e.cells
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                n.checked_add(1).filter(|n| *n <= e.request.maximum)
            })
            .map_err(|n| {
                HostError::limit(
                    "create Cell",
                    "live cells",
                    e.request.maximum,
                    n.saturating_add(1),
                )
            })?;
        Ok(())
    }
    pub fn release_cell(&mut self, g: Grant) {
        if let Some(e) = self.entries.get(g.index)
            && g.host == self.id
            && g.generation == e.generation
            && e.request.kind == Kind::State
        {
            let _ = e
                .cells
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    Some(n.saturating_sub(1))
                });
            self.reclaim_if_unused(g.index);
        }
    }
    pub fn now(&self, g: Grant) -> Result<i128, HostError> {
        self.entry(g, Kind::Clock)?;
        if self.test {
            return self.clock.ok_or_else(|| HostError::requirement(Reason::ClockUnavailable, "read Clock", "The selected clock has no reading.", "Set a clock reading through the test host, or handle the ClockUnavailable outcome."));
        }
        let (duration, negative) =
            match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => (d, false),
                Err(e) => (e.duration(), true),
            };
        // Duration is bounded by u64 seconds plus subsecond nanoseconds. Its
        // complete range fits in i128, including the sign before the epoch.
        let value =
            i128::from(duration.as_secs()) * 1_000_000_000 + i128::from(duration.subsec_nanos());
        Ok(if negative { -value } else { value })
    }

    /// Create explicit directories in a memory test fixture, without spending a grant's write quota.
    pub fn seed_directory(&mut self, g: Grant, path: &str) -> Result<(), HostError> {
        if !self.memory {
            return Err(HostError::request(
                "test host",
                "directory",
                "Directory fixtures require a memory host.",
            ));
        }
        let path = relative(path).map_err(|_| {
            HostError::request("test host", "path", "Use a valid relative fixture path.")
        })?;
        let entry = self
            .entries
            .get(g.index)
            .ok_or_else(|| HostError::internal("seed directory", "grant missing"))?;
        self.entry(g, entry.request.kind)?;
        let Storage::Memory(files, root) = &entry.storage else {
            return Err(HostError::request(
                "test host",
                "grant",
                "Select a memory file grant.",
            ));
        };
        let mut nodes = self
            .file_nodes
            .lock()
            .map_err(|_| HostError::internal("seed directory", "namespace poisoned"))?;
        let root = files_memory::current(root).map_err(|_| {
            HostError::request("test host", "root", "The fixture root was removed.")
        })?;
        let files = files
            .lock()
            .map_err(|_| HostError::internal("seed directory", "files poisoned"))?;
        let key = root.join(path);
        if key
            .ancestors()
            .take_while(|p| p.starts_with(&root))
            .any(|p| files.contains_key(p))
        {
            return Err(HostError::request(
                "test host",
                "path",
                "A file occupies this fixture path or its parent.",
            ));
        }
        files_memory::preserve_parents(&mut nodes, &root, &key);
        nodes.insert(
            key,
            files_memory::Node {
                kind: files::EntryKind::Directory,
            },
        );
        Ok(())
    }
    pub fn seed(&mut self, g: Grant, path: &str, bytes: Vec<u8>) -> Result<(), HostError> {
        if !self.test {
            return Err(HostError::state(
                "seed file",
                "the host is running normally",
                "Seed files only through an explicit memory test host.",
            ));
        }
        let path = relative(path).map_err(|_| {
            HostError::requirement(
                Reason::GrantRequest,
                "seed file",
                "The seed path is not relative to the grant root.",
                "Use a nonempty relative path without parent traversal.",
            )
        })?;
        let e = self
            .entries
            .get_mut(g.index)
            .filter(|e| {
                g.host == self.id
                    && g.generation == e.generation
                    && e.active.load(Ordering::Acquire)
            })
            .ok_or_else(|| {
                HostError::grant(None, "a live memory-file grant", None, GrantState::Unknown)
            })?;
        let Storage::Memory(files, root) = &mut e.storage else {
            return Err(HostError::grant(
                Some(&e.request.name),
                "a memory-file grant",
                Some(e.request.kind.source()),
                GrantState::WrongKind,
            ));
        };
        let mut nodes = self
            .file_nodes
            .lock()
            .map_err(|_| HostError::internal("seed memory file", "namespace poisoned"))?;
        let root = files_memory::current(root)
            .map_err(|_| HostError::internal("seed memory file", "root removed"))?;
        let key = root.join(path);
        if nodes
            .get(&key)
            .is_some_and(|n| n.kind == files::EntryKind::Directory)
        {
            return Err(HostError::internal(
                "seed memory file",
                "name is a directory",
            ));
        }
        files_memory::preserve_parents(&mut nodes, &root, &key);
        files
            .lock()
            .map_err(|_| HostError::internal("seed memory file", "file map poisoned"))?
            .insert(key, Arc::new(bytes));
        Ok(())
    }
    pub fn read(&mut self, g: Grant, path: &str) -> Result<Vec<u8>, ReadIssue> {
        self.read_bounded(g, path, usize::MAX)
    }
    /// Additional caller memory bound, always intersected with granted rights.
    pub fn read_bounded(
        &mut self,
        g: Grant,
        path: &str,
        maximum: usize,
    ) -> Result<Vec<u8>, ReadIssue> {
        let path = self.scoped_whole(g, Kind::FileRead, files::Actions::READ, path)?;
        let maximum = maximum.min(self.read_allowance(g)?);
        let fault = if matches!(self.fault, Some(Fault::ReadAfter(_))) {
            self.fault.take()
        } else {
            None
        };
        let e = self
            .entry(g, Kind::FileRead)
            .map_err(|_| ReadIssue::Denied)?;
        let mut bytes = match &e.storage {
            Storage::Real(root) => {
                let bytes = unix::read(root, &path, e.request.maximum.min(maximum), fault)?;
                self.charge_read(g, bytes.len())?;
                return Ok(bytes);
            }
            Storage::Memory(files, root) => {
                let _namespace = self
                    .file_nodes
                    .lock()
                    .map_err(|_| ReadIssue::Other("memory-lock"))?;
                let root = files_memory::current(root).map_err(|_| ReadIssue::Missing)?;
                let files = files.lock().map_err(|_| ReadIssue::Other("memory-lock"))?;
                let bytes = files.get(&root.join(&path)).ok_or(ReadIssue::Missing)?;
                if bytes.len() > e.request.maximum.min(maximum) {
                    return Err(ReadIssue::TooLarge);
                }
                let mut result = Vec::new();
                result
                    .try_reserve_exact(bytes.len())
                    .map_err(|_| ReadIssue::TooLarge)?;
                result.extend_from_slice(bytes);
                result
            }
            _ => return Err(ReadIssue::Denied),
        };
        if bytes.len() > e.request.maximum {
            return Err(ReadIssue::TooLarge);
        }
        if let Some(Fault::ReadAfter(n)) = fault
            && n <= bytes.len()
        {
            bytes.truncate(n);
            return Err(ReadIssue::Interrupted(bytes));
        }
        self.charge_read(g, bytes.len())?;
        Ok(bytes)
    }
    pub fn save(
        &mut self,
        g: Grant,
        path: &str,
        bytes: &[u8],
        expected: Option<&str>,
    ) -> Result<Receipt, WriteIssue> {
        self.save_in_task(g, path, bytes, expected, None)
    }
    /// Apply task admission under the shared serialization lock before writing.
    pub fn save_in_task(
        &mut self,
        g: Grant,
        path: &str,
        bytes: &[u8],
        expected: Option<&str>,
        task: Option<&tasks::TaskContext>,
    ) -> Result<Receipt, WriteIssue> {
        let cancellation = task
            .map(tasks::TaskContext::cancellation)
            .unwrap_or_default();
        let mut b = files::Budget {
            maximum_entries: usize::MAX,
            maximum_bytes: 64 << 20,
            maximum_steps: usize::MAX,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation: &cancellation,
            active: Vec::new(),
        };
        self.save_in_task_bounded(g, path, bytes, expected, task, &mut b)
            .unwrap_or_else(|failure| {
                Err(match failure {
                    files::Failure::Domain(files::Issue::Interrupted(_)) => {
                        WriteIssue::Interrupted(WriteState::NoWrite)
                    }
                    files::Failure::Domain(files::Issue::Other(code)) => WriteIssue::Other(code),
                    files::Failure::Domain(_) => WriteIssue::Denied,
                    _ => WriteIssue::Other("filesystem-admission"),
                })
            })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn save_in_task_bounded(
        &mut self,
        g: Grant,
        path: &str,
        bytes: &[u8],
        expected: Option<&str>,
        task: Option<&tasks::TaskContext>,
        b: &mut files::Budget<'_>,
    ) -> files::Result<Result<Receipt, WriteIssue>> {
        b.hold(
            path.len()
                .checked_mul(4)
                .and_then(|n| n.checked_add(4096))
                .ok_or(files::Failure::Allocation)?,
        )?;
        let ticket = self.file_guard(b.cancellation)?;
        let action = if expected.is_some() {
            files::Actions::REPLACE
        } else {
            files::Actions::CREATE
        };
        let scoped = self.scoped_whole(g, Kind::FileWrite, action, path);
        let result = (|| {
            let normalized = match scoped.clone() {
                Ok(path) => path,
                Err(_) => return Ok(Err(WriteIssue::Denied)),
            };
            let entry = match self.entry(g, Kind::FileWrite) {
                Ok(entry) => entry,
                Err(_) => return Ok(Err(WriteIssue::Denied)),
            };
            let namespace = self.file_leases.clone();
            let leases = namespace
                .lock()
                .map_err(|_| files::Issue::Other("namespace-lock"))?;
            leases.check(&entry.storage, &normalized, None, b)?;
            Ok((|| {
                let path = scoped.clone().map_err(|_| WriteIssue::Denied)?;
                self.entry(g, Kind::FileWrite)
                    .map_err(|_| WriteIssue::Denied)?;
                let durable = self
                    .entry(g, Kind::FileWrite)
                    .map_err(|_| WriteIssue::Denied)?
                    .request
                    .persistence
                    == Persistence::Durable;
                let fault = if matches!(
                    self.fault,
                    Some(Fault::WriteAfter(_) | Fault::BeforePublish | Fault::AfterPublish)
                ) || durable
                    && matches!(self.fault, Some(Fault::SyncFile | Fault::SyncDirectory))
                {
                    self.fault.take()
                } else {
                    None
                };
                let e = self
                    .entry(g, Kind::FileWrite)
                    .map_err(|_| WriteIssue::Denied)?;
                #[cfg(test)]
                queued_write_tests::before_lock();
                let mut written = e
                    .written
                    .lock()
                    .map_err(|_| WriteIssue::Other("quota-lock"))?;
                // A grant may be revoked while another task owns the serialization lock.
                self.entry(g, Kind::FileWrite)
                    .map_err(|_| WriteIssue::Denied)?;
                if bytes.len() > e.request.maximum.saturating_sub(*written)
                    || bytes.len() as u64 > e.write_limits.available()
                {
                    return Err(WriteIssue::TooLarge);
                }
                if let Some(expected) = expected
                    && (expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(WriteIssue::Conflict);
                }
                if let Some(task) = task {
                    if task.is_cancelled() {
                        return Err(WriteIssue::Interrupted(WriteState::NoWrite));
                    }
                    task.external_started();
                }
                let result = match &e.storage {
                    Storage::Real(root) => unix::save(
                        root,
                        &path,
                        bytes,
                        expected,
                        e.request.persistence,
                        e.request.maximum,
                        fault,
                    ),
                    Storage::Memory(files, root) => {
                        let nodes = self
                            .file_nodes
                            .lock()
                            .map_err(|_| WriteIssue::Other("memory-lock"))?;
                        let root = files_memory::current(root).map_err(|_| WriteIssue::Denied)?;
                        let mut files =
                            files.lock().map_err(|_| WriteIssue::Other("memory-lock"))?;
                        let key = root.join(&path);
                        if nodes.contains_key(&key) {
                            return Err(WriteIssue::AlreadyExists);
                        }
                        files_memory::parents(&files, &nodes, &root, &path)
                            .map_err(|_| WriteIssue::Denied)?;
                        match (expected, files.get(&key)) {
                            (None, Some(_)) => return Err(WriteIssue::AlreadyExists),
                            (Some(want), Some(old)) if hash(old) != want.to_ascii_lowercase() => {
                                return Err(WriteIssue::Conflict);
                            }
                            (Some(_), None) => return Err(WriteIssue::Conflict),
                            _ => {}
                        }
                        if matches!(fault, Some(Fault::WriteAfter(_) | Fault::BeforePublish)) {
                            return Err(WriteIssue::Interrupted(WriteState::NoWrite));
                        }
                        if e.request.persistence == Persistence::Durable
                            && fault == Some(Fault::SyncFile)
                        {
                            return Err(WriteIssue::UnsupportedGuarantee);
                        }
                        let mut stored = Vec::new();
                        stored
                            .try_reserve_exact(bytes.len())
                            .map_err(|_| WriteIssue::TooLarge)?;
                        stored.extend_from_slice(bytes);
                        files.insert(key, Arc::new(stored));
                        if fault == Some(Fault::AfterPublish)
                            || e.request.persistence == Persistence::Durable
                                && fault == Some(Fault::SyncDirectory)
                        {
                            Err(WriteIssue::Interrupted(WriteState::CommitUnknown))
                        } else {
                            Ok(Receipt {
                                path,
                                byte_count: bytes.len(),
                                content_hash: hash(bytes),
                                persistence: if e.request.persistence == Persistence::Accepted {
                                    Persistence::Written
                                } else {
                                    e.request.persistence
                                },
                                atomic: true,
                            })
                        }
                    }
                    Storage::None => Err(WriteIssue::Denied),
                };
                // The serialization lock is held, so the narrowed totals still allow these.
                let spent = match &result {
                    Ok(_) | Err(WriteIssue::Interrupted(WriteState::CommitUnknown)) => bytes.len(),
                    Err(WriteIssue::Interrupted(WriteState::PartialWrite {
                        byte_count, ..
                    })) => *byte_count,
                    _ => 0,
                };
                *written += spent;
                e.write_limits.charge(spent as u64);
                result
            })())
        })();
        ticket.settle();
        result
    }
    /// Attenuation preserves kind and shares the parent's cumulative allowance.
    pub fn attenuate(
        &mut self,
        g: Grant,
        subdirectory: &str,
        maximum: usize,
    ) -> Result<Grant, HostError> {
        let kind = self
            .entries
            .get(g.index)
            .ok_or_else(|| {
                HostError::grant(None, "a registered capability", None, GrantState::Unknown)
            })?
            .request
            .kind;
        let e = self.entry(g, kind)?;
        if !matches!(kind, Kind::FileRead | Kind::FileWrite) {
            return Err(HostError::grant(
                Some(&e.request.name),
                "FileRead or FileWrite",
                Some(kind.source()),
                GrantState::WrongKind,
            ));
        }
        if maximum == 0 || maximum > e.request.maximum {
            let mut error = HostError::requirement(
                Reason::GrantAttenuation,
                "attenuate grant",
                format!(
                    "Grant `{}` cannot be narrowed to {maximum}.",
                    e.request.name
                ),
                "Choose a positive allowance no greater than the parent's remaining configured bound.",
            );
            error.fact(FactValue::Authority {
                grant: Some(e.request.name.clone()),
                required: kind.source().into(),
                available: Some(kind.source().into()),
                state: "active".into(),
            });
            error.fact(FactValue::Bounds {
                domain: "attenuated allowance".into(),
                minimum: Some("1".into()),
                maximum: Some(e.request.maximum.to_string()),
                observed: maximum.to_string(),
            });
            return Err(error);
        }
        let sub = if subdirectory.is_empty() {
            String::new()
        } else {
            relative(subdirectory).map_err(|_| HostError::request(&e.request.name, "root", "Attenuation needs a relative path within the original file root, without parent traversal."))?
        };
        if !sub.is_empty()
            && e.request
                .file_policy
                .is_some_and(|p| p.scope != files::Scope::Tree)
        {
            return Err(HostError::request(
                &e.request.name,
                "root",
                "Only a whole-tree file grant can be narrowed to a folder beneath its root.",
            ));
        }
        if e.lineage.len() > MAXIMUM_NARROWINGS {
            return Err(HostError::limit(
                "attenuate grant",
                "grant lineage depth",
                MAXIMUM_NARROWINGS,
                e.lineage.len(),
            ));
        }
        let mut request = e.request.clone();
        request.maximum = maximum;
        request.name = format!("{}#{}", request.name, self.narrowings);
        if let Some(root) = &mut request.root {
            *root = root.join(&sub);
        } else if !sub.is_empty() {
            request.root = Some(PathBuf::from(&sub));
        }
        let storage = match &e.storage {
            Storage::Memory(f, root) => {
                let mut nodes = self.file_nodes.lock().map_err(|_| {
                    HostError::internal("attenuate memory root", "namespace poisoned")
                })?;
                let captured =
                    files_memory::capture_root(&mut nodes, f, root, &sub).map_err(|_| {
                        HostError::request(
                            &e.request.name,
                            "root",
                            "Attenuation requires an existing directory beneath this root.",
                        )
                    })?;
                Storage::Memory(Arc::clone(f), captured)
            }
            Storage::Real(root) => Storage::Real(unix::attenuate(root, &sub).map_err(|error| {
                HostError::io("open the attenuated root", Some(Path::new(&sub)), &error)
            })?),
            Storage::None => Storage::None,
        };
        let written = Arc::clone(&e.written);
        let read_totals = e.read_totals.clone();
        let write_limits = e.write_limits.clone();
        let exact = e.exact.clone();
        let mut lineage = e.lineage.clone();
        let deadline = e.deadline;
        let (index, generation) = self.vacant_slot().ok_or_else(|| {
            HostError::limit(
                "attenuate grant",
                "live grants",
                MAXIMUM_LIVE_GRANTS,
                MAXIMUM_LIVE_GRANTS + 1,
            )
        })?;
        let active = Arc::new(AtomicBool::new(true));
        lineage.push(active.clone());
        self.narrowings += 1;
        self.place(
            index,
            Entry {
                request,
                generation,
                active,
                storage,
                cells: Arc::new(AtomicUsize::new(0)),
                lineage,
                narrowed: true,
                released: false,
                reclaimed: false,
                deadline,
                written,
                read_totals,
                write_limits,
                exact,
                file_resource_grant: Arc::default(),
                console: None,
            },
        );
        Ok(Grant {
            host: self.id,
            index,
            generation,
        })
    }
}
/// Parse declarations and mappings only. This function never opens application roots.
pub fn selections(
    manifest: &str,
    base: &Path,
    mappings: &[String],
    parameters: &[(String, String)],
) -> Result<Vec<Request>, HostError> {
    launch_selections(manifest, base, mappings, parameters).map(|selected| selected.requests)
}

/// Launch requests in capability-parameter order, with each Environment
/// request's selected names, which a plain `Request` cannot carry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchSelections {
    pub requests: Vec<Request>,
    pub environments: BTreeMap<String, EnvironmentRequest>,
    /// Each selected entropy, secret and secret-export request, by name.
    pub security: BTreeMap<String, security::SecurityRequest>,
    /// Seconds each named grant lasts from launch, when its policy sets a lifetime.
    pub lifetimes: BTreeMap<String, u64>,
    /// Each named provider grant's call total, when its policy sets a finite one.
    pub provider_calls: BTreeMap<String, u64>,
    /// Each named console grant's actions, when a launch policy lists them.
    pub console: BTreeMap<String, console::ConsoleActions>,
    /// Each named HTTP client grant's policy.
    pub http: BTreeMap<String, http_policy::HttpPolicy>,
    /// Each named HTTP listener policy.
    pub http_servers: BTreeMap<String, http_server_policy::HttpServerPolicy>,
    /// The launch policy's own protected destinations.
    pub protected: http_policy::Protected,
    /// Each named database grant's policy, with its root resolved.
    pub databases: BTreeMap<String, database_policy::DatabasePolicy>,
    /// The labels of optional entry parameters this launch leaves without a grant; they receive
    /// `absent`, and have no request.
    pub absent: BTreeSet<String>,
}

impl Host {
    /// The optional entry labels the installed selections left without a grant.
    pub fn absent_entry_labels(&self) -> &BTreeSet<String> {
        &self.absent_entry
    }
    /// Install every selected grant, environment snapshots and secret slots
    /// included, and return them in request order. Secret-export grants are
    /// installed last, after the secret grants they name.
    pub fn install_selections(
        &mut self,
        selected: LaunchSelections,
    ) -> Result<Vec<Grant>, HostError> {
        self.install_selections_from(selected, None)
    }

    /// `install_selections` with secret slots resolved from explicit
    /// values instead of the process environment; test hosts only.
    pub fn install_selections_with(
        &mut self,
        selected: LaunchSelections,
        values: &[(String, Option<Vec<u8>>)],
    ) -> Result<Vec<Grant>, HostError> {
        if !self.test {
            return Err(HostError::state(
                "install fixed secret slots",
                "the host reads the process environment",
                "Create an explicit test host before supplying slot values.",
            ));
        }
        self.install_selections_from(selected, Some(values))
    }

    fn install_selections_from(
        &mut self,
        selected: LaunchSelections,
        values: Option<&security::SlotValues>,
    ) -> Result<Vec<Grant>, HostError> {
        let LaunchSelections {
            requests,
            environments,
            security,
            lifetimes,
            provider_calls,
            console,
            http,
            http_servers,
            protected,
            databases,
            absent,
        } = selected;
        self.absent_entry = absent;
        self.protect_destinations(protected);
        let mut installed: Vec<Option<Grant>> = Vec::with_capacity(requests.len());
        let mut secrets: BTreeMap<String, Grant> = BTreeMap::new();
        for request in &requests {
            let grant = match request.kind {
                // Several mappings of one request share its snapshot.
                Kind::Environment => {
                    let environment =
                        environments.get(&request.name).cloned().ok_or_else(|| {
                            HostError::request(
                                &request.name,
                                "names",
                                "An environment grant needs its selected names.",
                            )
                        })?;
                    Some(self.environment_grant(environment)?)
                }
                Kind::Entropy | Kind::Secret => {
                    if let Some(grant) = secrets.get(&request.name) {
                        Some(*grant)
                    } else {
                        let grant = match security.get(&request.name) {
                            Some(security::SecurityRequest::Entropy(entropy)) => {
                                self.entropy_grant(entropy.clone())?
                            }
                            Some(security::SecurityRequest::Secret(secret)) => match values {
                                Some(values) => self.secret_grant_with(secret.clone(), values)?,
                                None => self.secret_grant(secret.clone())?,
                            },
                            _ => {
                                return Err(HostError::request(
                                    &request.name,
                                    "kind",
                                    "A Security grant needs its request.",
                                ));
                            }
                        };
                        secrets.insert(request.name.clone(), grant);
                        Some(grant)
                    }
                }
                Kind::SecretExport => None,
                Kind::HttpClient => {
                    let policy = http.get(&request.name).cloned().ok_or_else(|| {
                        HostError::request(
                            &request.name,
                            "origins",
                            "An HTTP client grant needs its policy.",
                        )
                    })?;
                    Some(self.http_grant(&request.name, policy)?)
                }
                Kind::HttpServer => {
                    let policy = http_servers.get(&request.name).cloned().ok_or_else(|| {
                        HostError::request(
                            &request.name,
                            "listen",
                            "An HTTP listener grant needs its policy.",
                        )
                    })?;
                    Some(self.http_server_grant(&request.name, policy)?)
                }
                Kind::Database => {
                    let policy = databases.get(&request.name).cloned().ok_or_else(|| {
                        HostError::request(
                            &request.name,
                            "root",
                            "A database grant needs its policy.",
                        )
                    })?;
                    Some(self.database_grant(&request.name, policy)?)
                }
                _ => Some(self.grant(request.clone())?),
            };
            installed.push(grant);
        }
        let mut exports: BTreeMap<String, Grant> = BTreeMap::new();
        for (request, grant) in requests.iter().zip(&mut installed) {
            if grant.is_some() {
                continue;
            }
            if let Some(existing) = exports.get(&request.name) {
                *grant = Some(*existing);
                continue;
            }
            let Some(security::SecurityRequest::Export(export)) = security.get(&request.name)
            else {
                return Err(HostError::request(
                    &request.name,
                    "kind",
                    "A secret-export grant needs its request.",
                ));
            };
            let from = secrets
                .get(&export.from)
                .copied()
                .filter(|from| self.entry(*from, Kind::Secret).is_ok())
                .ok_or_else(|| {
                    HostError::request(
                        &request.name,
                        "from",
                        "Name a secret grant that this launch selects.",
                    )
                })?;
            let installed = self.secret_export_grant(export.clone(), from)?;
            exports.insert(request.name.clone(), installed);
            *grant = Some(installed);
        }
        let installed: Vec<Grant> = installed
            .into_iter()
            .map(|grant| grant.expect("every request installed"))
            .collect();
        for (request, grant) in requests.iter().zip(&installed) {
            if let Some(calls) = provider_calls.get(&request.name) {
                self.limit_provider_calls(*grant, *calls)?;
            }
            if let Some(actions) = console.get(&request.name) {
                self.entry(*grant, Kind::Console)?;
                self.entries[grant.index].console = Some(*actions);
            }
        }
        let timed: Vec<(Grant, u64)> = requests
            .iter()
            .zip(&installed)
            .filter_map(|(request, grant)| Some((*grant, *lifetimes.get(&request.name)?)))
            .collect();
        self.start_lifetimes(&timed)?;
        Ok(installed)
    }
}

/// Requests that select no environment names.
impl From<Vec<Request>> for LaunchSelections {
    fn from(requests: Vec<Request>) -> Self {
        Self {
            requests,
            environments: BTreeMap::new(),
            security: BTreeMap::new(),
            lifetimes: BTreeMap::new(),
            provider_calls: BTreeMap::new(),
            console: BTreeMap::new(),
            http: BTreeMap::new(),
            http_servers: BTreeMap::new(),
            protected: http_policy::Protected::default(),
            databases: BTreeMap::new(),
            absent: BTreeSet::new(),
        }
    }
}

pub fn launch_selections(
    manifest: &str,
    base: &Path,
    mappings: &[String],
    parameters: &[(String, String)],
) -> Result<LaunchSelections, HostError> {
    let doc: toml::Value = manifest.parse().map_err(|error: toml::de::Error| {
        let mut e = HostError::requirement(
            Reason::GrantRequest,
            "read grant declarations",
            "The launch manifest is not valid TOML.",
            "Correct the manifest syntax before selecting grants.",
        );
        e.fact(FactValue::Syntax {
            expected: vec!["TOML 1.0".into()],
            found: error.message().into(),
        });
        if let Some(span) = error.span() {
            e.fact(FactValue::Source {
                name: "launch manifest".into(),
                byte_offset: Some(span.start),
                byte_length: Some(span.len()),
            });
        }
        e
    })?;
    let grants = doc
        .get("grants")
        .and_then(|v| v.as_table())
        .ok_or_else(|| {
            HostError::requirement(
                Reason::GrantRequest,
                "read grant declarations",
                "The launch manifest has no `grants` table.",
                "Declare requested capabilities in `[grants]` before selecting them for execution.",
            )
        })?;
    let mut selected = BTreeMap::new();
    let labels = parameters
        .iter()
        .map(|(label, ty)| format!("{label}: {ty}"))
        .collect::<Vec<_>>();
    for mapping in mappings {
        let (label, name) = mapping
            .split_once('=')
            .filter(|(a, b)| !a.is_empty() && !b.is_empty())
            .ok_or_else(|| {
                HostError::selection(
                    "grant",
                    "a label=name mapping",
                    &labels,
                    "Use `--grant LABEL=NAME` to connect an entry argument to a declared grant.",
                )
            })?;
        if selected.insert(label, name).is_some() {
            return Err(HostError::selection(
                label,
                "one grant selection",
                &labels,
                "Keep one --grant mapping for each entry argument label.",
            ));
        }
    }
    let required = parameters
        .iter()
        .filter(|(_, ty)| !ty.starts_with("Option of "))
        .count();
    if selected
        .keys()
        .any(|label| !parameters.iter().any(|(p, _)| p == label))
        || parameters
            .iter()
            .filter(|(_, ty)| !ty.starts_with("Option of "))
            .any(|(p, _)| !selected.contains_key(p.as_str()))
    {
        let mut error = HostError::selection(
            "main",
            "exactly one grant per parameter",
            &labels,
            "Supply one `--grant LABEL=NAME` for each entry capability and remove extra mappings.",
        );
        error.fact(FactValue::Arity {
            role: "entry grant selections".into(),
            expected: required,
            actual: selected.len(),
        });
        error.fact(FactValue::Labels {
            accepted: parameters.iter().map(|p| p.0.clone()).collect(),
            supplied: selected.keys().map(|s| (*s).into()).collect(),
        });
        return Err(error);
    }
    let mut result = vec![];
    let mut environments = BTreeMap::new();
    let mut security = BTreeMap::new();
    let mut absent = BTreeSet::new();
    for (label, ty) in parameters {
        // An optional parameter, `Option of K`, may be left unmapped; it receives `absent`.
        let (optional, ty) = match ty.strip_prefix("Option of ") {
            Some(inner) => (true, inner),
            None => (false, ty.as_str()),
        };
        if optional && !selected.contains_key(label.as_str()) {
            absent.insert(label.clone());
            continue;
        }
        let name = selected.remove(label.as_str()).ok_or_else(|| {
            HostError::selection(
                label,
                ty,
                &labels,
                "Map this exact entry label using `--grant LABEL=NAME`.",
            )
        })?;
        let t = grants.get(name).and_then(|v| v.as_table()).ok_or_else(|| {
            HostError::selection(
                label,
                ty,
                &grants.keys().cloned().collect::<Vec<_>>(),
                "Select a grant table declared in this manifest.",
            )
        })?;
        if t.get("kind")
            .and_then(|v| v.as_str())
            .and_then(Kind::registered)
            == Some(Kind::Environment)
        {
            let request = environment::manifest_request(name, ty, t, grants)?;
            result.push(Request {
                file_policy: None,
                provider: None,
                name: name.into(),
                kind: Kind::Environment,
                root: None,
                maximum: request.maximum_bytes,
                persistence: Persistence::Accepted,
            });
            environments.insert(name.to_owned(), request);
            continue;
        }
        if let Some(kind @ (Kind::Entropy | Kind::Secret | Kind::SecretExport)) = t
            .get("kind")
            .and_then(|v| v.as_str())
            .and_then(Kind::registered)
        {
            let request = security::manifest_request(name, ty, kind, t, grants)?;
            result.push(Request {
                file_policy: None,
                provider: None,
                name: name.into(),
                kind,
                root: None,
                maximum: 1,
                persistence: Persistence::Accepted,
            });
            security.insert(name.to_owned(), request);
            continue;
        }
        if t.get("kind").and_then(|v| v.as_str()) == Some("provider") {
            if ty != "ProviderGrant" {
                return Err(HostError::grant(
                    Some(name),
                    ty,
                    Some("ProviderGrant"),
                    GrantState::WrongKind,
                ));
            }
            let data = serde_json::to_value(&doc).map_err(|error| {
                HostError::internal("read provider configuration", error.to_string())
            })?;
            let provider = rava_services::provider::ProviderRequest::from_manifest(&data, name)?;
            result.push(Request {
                file_policy: None,
                name: name.into(),
                kind: Kind::ProviderGrant,
                root: None,
                maximum: provider.maximum_bytes,
                persistence: Persistence::Written,
                provider: Some(provider),
            });
            continue;
        }
        let kind = match t.get("kind").and_then(|v| v.as_str()) {
            Some("application_urls") => Kind::ApplicationUrls,
            Some("file-read") => Kind::FileRead,
            Some("file-write") => Kind::FileWrite,
            Some("state") => Kind::State,
            Some("clock") => Kind::Clock,
            Some("console") => Kind::Console,
            Some("task") => Kind::TaskAuthority,
            _ => {
                return Err(HostError::request(
                    name,
                    "kind",
                    "Choose application_urls, file-read, file-write, state, clock, console, task, environment, entropy, secret, secret-export or provider.",
                ));
            }
        };
        if kind.source() != ty {
            return Err(HostError::grant(
                Some(name),
                ty,
                Some(kind.source()),
                GrantState::WrongKind,
            ));
        }
        let allowed: &[&str] = match kind {
            Kind::ProviderGrant => unreachable!("provider handled above"),
            Kind::ApplicationUrls => &["kind", "root", "maximum_bytes"],
            Kind::FileRead => &["kind", "root", "maximum_bytes", "maximum_entries"],
            Kind::FileWrite => &[
                "kind",
                "root",
                "maximum_bytes",
                "persistence",
                "maximum_entries",
                "remove",
            ],
            Kind::State => &["kind", "maximum_cells"],
            Kind::TaskAuthority => &["kind", "maximum_tasks"],
            Kind::Clock => &["kind"],
            Kind::Console => &["kind", "maximum_bytes"],
            Kind::Environment | Kind::Entropy | Kind::Secret | Kind::SecretExport => {
                unreachable!("registered kinds handled above")
            }
            Kind::HttpClient | Kind::HttpServer => {
                unreachable!("legacy tables name no HTTP client or server kind")
            }
            Kind::Database => unreachable!("legacy tables name no database kind"),
        };
        if let Some(key) = t.keys().find(|k| !allowed.contains(&k.as_str())) {
            let mut error =
                HostError::request(name, key, "Use only fields belonging to this grant kind.");
            error.fact(FactValue::Alternatives {
                namespace: "grant field".into(),
                owner: Some(kind.source().into()),
                names: allowed.iter().map(|s| (*s).into()).collect(),
            });
            return Err(error);
        }
        let bound = if kind == Kind::TaskAuthority {
            "maximum_tasks"
        } else if kind == Kind::State {
            "maximum_cells"
        } else {
            "maximum_bytes"
        };
        let maximum = if kind == Kind::Clock {
            1
        } else {
            t.get(bound)
                .and_then(|v| v.as_integer())
                .filter(|n| *n > 0)
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| {
                    let mut error = HostError::request(
                        name,
                        bound,
                        "Set a positive integer allowance that fits the host's address size.",
                    );
                    error.fact(FactValue::Bounds {
                        domain: bound.into(),
                        minimum: Some("1".into()),
                        maximum: Some(usize::MAX.to_string()),
                        observed: t
                            .get(bound)
                            .and_then(|v| v.as_integer())
                            .map_or_else(|| "not an integer".into(), |n| n.to_string()),
                    });
                    error
                })?
        };
        let root = if kind == Kind::ApplicationUrls {
            let root = t.get("root").and_then(|v| v.as_str()).ok_or_else(|| {
                HostError::request(
                    name,
                    "root",
                    "Supply an application URL namespace as a String.",
                )
            })?;
            rava_format::markup::namespace(root).map_err(|_| {
                HostError::request(
                    name,
                    "root",
                    "Use a namespace such as `/app/`: start and end with `/`, stay within the root, and omit whitespace, controls, backslashes, percent escapes, queries and fragments.",
                )
            })?;
            if maximum > 4096 {
                return Err(HostError::limit(
                    "create application URLs",
                    "URL bytes",
                    4096,
                    maximum,
                ));
            }
            Some(PathBuf::from(root))
        } else if matches!(kind, Kind::FileRead | Kind::FileWrite) {
            Some(
                base.join(
                    t.get("root")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty() && !s.contains('\0'))
                        .ok_or_else(|| {
                            HostError::request(
                                name,
                                "root",
                                "Set a nonempty directory path without NUL characters.",
                            )
                        })?,
                ),
            )
        } else {
            None
        };
        let persistence = if kind == Kind::FileWrite {
            match t.get("persistence").and_then(|v| v.as_str()) {
                None | Some("written") => Persistence::Written,
                Some("accepted") => Persistence::Accepted,
                Some("durable") => Persistence::Durable,
                _ => {
                    return Err(HostError::request(
                        name,
                        "persistence",
                        "Choose accepted, written or durable persistence.",
                    ));
                }
            }
        } else {
            Persistence::Written
        };
        let file_policy = if matches!(kind, Kind::FileRead | Kind::FileWrite) {
            let maximum_entries = match t.get("maximum_entries") {
                None => 65_536,
                Some(v) => v
                    .as_integer()
                    .filter(|n| *n > 0)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| {
                        HostError::request(
                            name,
                            "maximum_entries",
                            "Set a positive integer entry bound.",
                        )
                    })?,
            };
            let remove = match t.get("remove") {
                None => false,
                Some(v) => v.as_bool().ok_or_else(|| {
                    HostError::request(name, "remove", "Set a Boolean removal permission.")
                })?,
            };
            Some(files::Policy::legacy(maximum_entries, remove))
        } else {
            None
        };
        result.push(Request {
            file_policy,
            provider: None,
            name: name.into(),
            kind,
            root,
            maximum,
            persistence,
        });
    }
    Ok(LaunchSelections {
        requests: result,
        environments,
        security,
        lifetimes: BTreeMap::new(),
        provider_calls: BTreeMap::new(),
        console: BTreeMap::new(),
        http: BTreeMap::new(),
        http_servers: BTreeMap::new(),
        protected: http_policy::Protected::default(),
        databases: BTreeMap::new(),
        absent,
    })
}

/// Checked regular-file launch input, bounded before and during reading.
pub fn read_manifest(path: &Path) -> Result<String, HostError> {
    unix::manifest(path)
        .map_err(|error| HostError::io("read the launch manifest", Some(path), &error))
}

impl Host {
    /// Child runtimes retain the original grant identities and shared quotas. Their
    /// provider view borrows the parent's revocation ownership and I/O executor.
    pub fn fork_task(&self) -> Result<Self, HostError> {
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(self.entries.len())
            .map_err(|error| HostError::internal("copy task grants", error.to_string()))?;
        for entry in &self.entries {
            let storage = match &entry.storage {
                Storage::Memory(files, root) => Storage::Memory(files.clone(), root.clone()),
                Storage::Real(file) => Storage::Real(file.try_clone().map_err(|error| {
                    HostError::io(
                        "duplicate a task root descriptor",
                        entry.request.root.as_deref(),
                        &error,
                    )
                })?),
                Storage::None => Storage::None,
            };
            entries.push(Entry {
                request: entry.request.clone(),
                generation: entry.generation,
                active: entry.active.clone(),
                storage,
                cells: entry.cells.clone(),
                lineage: entry.lineage.clone(),
                narrowed: entry.narrowed,
                released: entry.released,
                reclaimed: entry.reclaimed,
                deadline: entry.deadline,
                written: entry.written.clone(),
                read_totals: entry.read_totals.clone(),
                write_limits: entry.write_limits.clone(),
                exact: entry.exact.clone(),
                file_resource_grant: entry.file_resource_grant.clone(),
                console: entry.console,
            });
        }
        Ok(Self {
            task_authorities: self.task_authorities.clone(),
            providers: self.providers.fork(),
            streams: BTreeMap::new(),
            next_stream: 1,
            files: self.files.clone(),
            file_nodes: self.file_nodes.clone(),
            file_leases: self.file_leases.clone(),
            console: self.console.clone(),
            id: self.id,
            entries,
            free: self.free.clone(),
            narrowings: self.narrowings,
            absent_entry: self.absent_entry.clone(),
            fault: self.fault,
            clock: self.clock,
            test: self.test,
            memory: self.memory,
            // Tasks share each grant's one captured snapshot.
            environments: self.environments.clone(),
            monotonic: self.monotonic.clone(),
            io_work: self.io_work.clone(),
            resources: self.resources.clone(),
            test_io: self.test_io.clone(),
            security: self.security.clone(),
            http: self.http.clone(),
            http_servers: self.http_servers.clone(),
            databases: self.databases.clone(),
        })
    }
    pub fn task_authority(&self, grant: Grant) -> Result<Arc<tasks::TaskAuthority>, HostError> {
        self.entry(grant, Kind::TaskAuthority)?;
        let authority = self.task_authorities.get(&grant.index).ok_or_else(|| {
            HostError::internal(
                "use task authority",
                "The validated TaskAuthority has no host state.",
            )
        })?;
        if authority.is_revoked() {
            return Err(HostError::grant(
                Some(&self.entries[grant.index].request.name),
                "TaskAuthority",
                Some("TaskAuthority"),
                GrantState::TaskRevoked,
            ));
        }
        Ok(authority.clone())
    }
    pub fn task_revoker(&self, grant: Grant) -> Result<tasks::TaskRevoker, HostError> {
        self.task_authority(grant).map(Into::into)
    }
}

#[cfg(test)]
mod queued_write_tests;

pub mod project_creation;
