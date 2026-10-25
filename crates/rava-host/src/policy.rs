//! Launch policies: the runner's grants-only document (schema 2), the short flags `--read`
//! and `--write`, the `local-v1` profile, and the plan they produce. One evaluator serves
//! every launch path and yields the same `LaunchSelections` that manifests produce, so the
//! host installs grants from either source the same way.
mod description;
mod document;
mod executable;
mod migrate;
mod plan;
mod profile;
#[cfg(unix)]
mod spawn;

pub use description::{Description, MAXIMUM_DESCRIPTION_BYTES, Requirement, kind_of};
pub use document::DocumentInput;
pub use executable::{ELF_SECTION, MACHO_SECTION, MACHO_SEGMENT, read_description};
pub use migrate::{Migration, migrate};
pub use plan::{LimitOrigin, LimitValue, Origin, Plan, PlanEntry, PlanLimit};
pub use profile::{LOCAL_V1, LOCAL_V1_ENFORCEMENT, Profile};
#[cfg(unix)]
pub use spawn::{POLICY_DESCRIPTOR, launch};

use crate::{
    EnvironmentRequest, GrantState, HostError, Kind, LaunchSelections, Persistence, Request,
    files::{Actions, Policy, Scope},
};
use document::{Binding, Body, Document, Reader};
use rava_source::diagnostic::{FactValue, Reason};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagKind {
    Read,
    Write,
    /// `--site LABEL=ORIGIN`: one origin, for an HTTP client grant.
    Site,
    /// One explicitly selected loopback listener.
    Listen,
}
impl FlagKind {
    pub fn option(self) -> &'static str {
        match self {
            Self::Read => "--read",
            Self::Write => "--write",
            Self::Site => "--site",
            Self::Listen => "--listen",
        }
    }
}

/// A short launch flag: one entry label and one file or folder, or, for `--site`, one origin
/// (kept as written in `path`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flag {
    pub kind: FlagKind,
    pub label: String,
    pub path: PathBuf,
}
impl Flag {
    /// Reads a flag's `LABEL=PATH` value.
    pub fn parse(kind: FlagKind, value: &str) -> Result<Self, HostError> {
        match value.split_once('=') {
            Some((label, path))
                if !label.is_empty() && !path.is_empty() && !path.contains('\0') =>
            {
                Ok(Self {
                    kind,
                    label: label.to_owned(),
                    path: PathBuf::from(path),
                })
            }
            _ => Err(HostError::requirement(
                Reason::GrantSelection,
                "read launch flags",
                format!("`{} {value}` is not a LABEL=PATH value.", kind.option()),
                format!(
                    "Write `{} LABEL=PATH`, naming an entry label and one file or folder.",
                    kind.option()
                ),
            )),
        }
    }
}

/// What a launch received: an optional document, the flags, and the folder flag paths
/// resolve against.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub document: Option<DocumentInput>,
    pub flags: Vec<Flag>,
    pub working_directory: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Evaluated {
    pub selections: LaunchSelections,
    pub plan: Plan,
    /// The policy as resolved: absolute roots, flags folded in as named grants. `rava
    /// launch` passes exactly this text to the program it starts.
    pub document: String,
}

/// The source type an entry parameter declares for each schema 2 kind.
fn source_type(kind: &str) -> &'static str {
    match kind {
        "file-read" => Kind::FileRead.source(),
        "file-write" => Kind::FileWrite.source(),
        "console" => Kind::Console.source(),
        "state" => Kind::State.source(),
        "task" => Kind::TaskAuthority.source(),
        "clock" => Kind::Clock.source(),
        "environment" => Kind::Environment.source(),
        "application_urls" => Kind::ApplicationUrls.source(),
        "entropy" => Kind::Entropy.source(),
        "secret" => Kind::Secret.source(),
        "secret-export" => Kind::SecretExport.source(),
        "http-client" => Kind::HttpClient.source(),
        "http-server" => Kind::HttpServer.source(),
        "database" => Kind::Database.source(),
        _ => Kind::ProviderGrant.source(),
    }
}

/// A binding's resolved grant, shared by every label bound to it.
#[derive(Clone)]
struct Resolved {
    request: Request,
    environment: Option<EnvironmentRequest>,
    security: Option<crate::security::SecurityRequest>,
    /// A provider grant's finite call total.
    calls: Option<u64>,
    /// A console grant's listed actions.
    console: Option<crate::console::ConsoleActions>,
    /// An HTTP client grant's policy.
    http: Option<crate::http_policy::HttpPolicy>,
    http_server: Option<crate::http_server_policy::HttpServerPolicy>,
    /// A database grant's policy, with its root resolved.
    database: Option<crate::database_policy::DatabasePolicy>,
    entry: PlanEntry,
}

/// Evaluates a launch's document and flags against the entry's grant parameters, given as
/// `(label, source type)` in order. Nothing is opened: file roots are only checked to exist
/// with the expected type and resolved to absolute paths.
pub fn evaluate(inputs: &Inputs, parameters: &[(String, String)]) -> Result<Evaluated, HostError> {
    let document = match &inputs.document {
        Some(input) => Some((input, Reader::new(input).read()?)),
        None => None,
    };
    let profile = document.as_ref().map_or(LOCAL_V1, |(_, d)| d.profile);
    let labels: Vec<String> = parameters
        .iter()
        .map(|(label, ty)| format!("{label}: {ty}"))
        .collect();
    let mut sources: BTreeMap<&str, Source<'_>> = BTreeMap::new();
    if let Some((_, document)) = &document {
        for (label, binding) in &document.bindings {
            sources.insert(label, Source::Document(binding));
        }
    }
    for flag in &inputs.flags {
        if sources.insert(&flag.label, Source::Flag(flag)).is_some() {
            return Err(HostError::selection(
                &flag.label,
                "one grant",
                &labels,
                "Give each entry label once: in the launch policy or by one flag, not both.",
            ));
        }
    }
    for label in sources.keys() {
        if !parameters.iter().any(|(p, _)| p == label) {
            let mut error = HostError::selection(
                label,
                "an entry argument with this label",
                &labels,
                "Remove the binding or flag; the program's entry has no argument with this label.",
            );
            error.fact(FactValue::Labels {
                accepted: parameters.iter().map(|(p, _)| p.clone()).collect(),
                supplied: sources.keys().map(|s| (*s).to_owned()).collect(),
            });
            return Err(error);
        }
    }
    let flat = document
        .as_ref()
        .map(|(_, d)| flattened(d))
        .unwrap_or_default();
    let mut resolved: BTreeMap<String, Resolved> = BTreeMap::new();
    let mut selections = LaunchSelections::default();
    if let Some((_, document)) = &document {
        selections.protected = document.protected.clone();
    }
    let mut entries = Vec::new();
    let mut bindings = toml::Table::new();
    let mut grants = toml::Table::new();
    for (label, ty) in parameters {
        // An optional parameter, `Option of K`, may be left unbound or fail to install; either
        // way it receives `absent`, and the plan says why.
        let (optional, ty) = match ty.strip_prefix("Option of ") {
            Some(inner) => (true, inner),
            None => (false, ty.as_str()),
        };
        let (name, origin, body, lifetime) = match sources.get(label.as_str()) {
            Some(Source::Document(Binding::Grant(name))) => {
                let (input, document) = document.as_ref().expect("a document binding");
                let spec = &document.grants[name];
                (
                    name.clone(),
                    Origin::Policy {
                        document: input.name.clone(),
                        line: spec.line,
                    },
                    spec.body.clone(),
                    spec.lifetime_seconds,
                )
            }
            Some(Source::Flag(flag)) if flag.kind == FlagKind::Listen => {
                let written = flag.path.to_string_lossy();
                let policy = written.parse::<std::net::SocketAddr>().ok().and_then(crate::http_server_policy::HttpServerPolicy::loopback)
                    .ok_or_else(||HostError::requirement(Reason::GrantSelection,"read launch flags",
                        format!("`--listen {}={written}` needs a literal loopback IP:port.",flag.label),
                        "Use --listen LABEL=127.0.0.1:PORT or --listen LABEL=[::1]:PORT; select other interfaces in a launch policy."))?;
                (
                    format!("{} {}", flag.kind.option(), flag.label),
                    Origin::Flag {
                        option: flag.kind.option(),
                    },
                    Body::HttpServer(Box::new(policy), vec![]),
                    None,
                )
            }
            Some(Source::Flag(flag)) if flag.kind == FlagKind::Site => {
                let written = flag.path.to_string_lossy().into_owned();
                let origin = crate::http_policy::Origin::parse(&written).map_err(|expected| {
                    HostError::requirement(
                        Reason::GrantSelection,
                        "read launch flags",
                        format!("`--site {}={written}` does not name an origin.", flag.label),
                        format!("Write `--site LABEL=ORIGIN` with {expected}."),
                    )
                })?;
                (
                    format!("{} {}", flag.kind.option(), flag.label),
                    Origin::Flag {
                        option: flag.kind.option(),
                    },
                    Body::HttpClient(Box::new(crate::http_policy::HttpPolicy::site(origin))),
                    None,
                )
            }
            Some(Source::Flag(flag)) => (
                format!("{} {}", flag.kind.option(), flag.label),
                Origin::Flag {
                    option: flag.kind.option(),
                },
                Body::File {
                    write: flag.kind == FlagKind::Write,
                    root: String::new(),
                    actions: Actions::NONE,
                    recursive: None,
                    persistence: None,
                    limits: Default::default(),
                },
                None,
            ),
            Some(Source::Document(Binding::Absent)) | None if optional => {
                selections.absent.insert(label.clone());
                entries.push(PlanEntry::absent(
                    label,
                    "",
                    Origin::Unbound,
                    description::kind_of(ty).unwrap_or("unsupported"),
                    "unbound".into(),
                ));
                continue;
            }
            Some(Source::Document(Binding::Absent)) | None => {
                return Err(HostError::selection(
                    label,
                    ty,
                    &labels,
                    "Bind this label to a grant in the launch policy, or give it with `--read LABEL=PATH` or `--write LABEL=PATH`.",
                ));
            }
        };
        let expected = source_type(body.kind_name());
        if expected != ty {
            return Err(HostError::grant(
                Some(&name),
                ty,
                Some(expected),
                GrantState::WrongKind,
            ));
        }
        if !resolved.contains_key(&name) {
            let base = inputs.document.as_ref().and_then(|d| d.base.as_deref());
            let flag = match sources.get(label.as_str()) {
                Some(Source::Flag(flag)) => Some(*flag),
                _ => None,
            };
            let kind = body.kind_name();
            let mut value = match resolve(
                &name,
                ty,
                origin.clone(),
                body,
                &profile,
                base,
                &inputs.working_directory,
                flag,
                &flat,
            ) {
                Ok(value) => value,
                Err(error) if optional => {
                    selections.absent.insert(label.clone());
                    entries.push(PlanEntry::absent(
                        label,
                        &name,
                        origin,
                        kind,
                        error.to_string(),
                    ));
                    continue;
                }
                Err(error) => return Err(error),
            };
            value.entry.lifetime_seconds = lifetime;
            resolved.insert(name.clone(), value);
        }
        let value = &resolved[&name];
        let written = resolved_name(&name, document.as_ref().map(|(_, d)| d));
        if !grants.contains_key(&written) {
            let mut raw = match (sources.get(label.as_str()), &document) {
                (Some(Source::Document(Binding::Grant(n))), Some((_, d))) => {
                    d.grants[n].raw.clone()
                }
                _ => toml::Table::new(),
            };
            if let Some(policy) = &value.http_server {
                let lifetime = raw.get("lifetime_seconds").cloned();
                raw = server_table(policy);
                if let Some(lifetime) = lifetime {
                    raw.insert("lifetime_seconds".into(), lifetime);
                }
            }
            grants.insert(
                written.clone(),
                toml::Value::Table(resolved_table(raw, &value.entry)),
            );
        }
        bindings.insert(label.clone(), toml::Value::String(written));
        selections.requests.push(value.request.clone());
        if let Some(seconds) = value.entry.lifetime_seconds {
            selections.lifetimes.insert(name.clone(), seconds);
        }
        if let Some(calls) = value.calls {
            selections.provider_calls.insert(name.clone(), calls);
        }
        if let Some(actions) = value.console {
            selections.console.insert(name.clone(), actions);
        }
        if let Some(policy) = &value.http {
            selections.http.insert(name.clone(), policy.clone());
        }
        if let Some(policy) = &value.http_server {
            selections.http_servers.insert(name.clone(), policy.clone());
        }
        if let Some(policy) = &value.database {
            selections.databases.insert(name.clone(), policy.clone());
        }
        if let Some(environment) = &value.environment {
            selections
                .environments
                .insert(name.clone(), environment.clone());
        }
        if let Some(security) = &value.security {
            selections.security.insert(name.clone(), security.clone());
        }
        let mut entry = value.entry.clone();
        entry.label = label.clone();
        entries.push(entry);
    }
    let mut text = toml::Table::new();
    text.insert("schema".into(), toml::Value::Integer(2));
    text.insert("profile".into(), toml::Value::String(profile.name.into()));
    text.insert("bindings".into(), toml::Value::Table(bindings));
    text.insert("grants".into(), toml::Value::Table(grants));
    let document = toml::to_string(&text).map_err(|error| {
        HostError::internal("write the resolved launch policy", error.to_string())
    })?;
    let protected = if selections.http.is_empty() {
        Vec::new()
    } else {
        crate::http_policy::PROTECTED_ADDRESSES
            .iter()
            .chain(crate::http_policy::PROTECTED_NAMES.iter())
            .map(|destination| ((*destination).to_owned(), "pinned table protected-v1"))
            .chain(
                selections
                    .protected
                    .ranges
                    .iter()
                    .map(|range| {
                        (
                            format!("{}/{}", range.address, range.prefix),
                            "launch policy",
                        )
                    })
                    .chain(
                        selections
                            .protected
                            .names
                            .iter()
                            .map(|name| (name.clone(), "launch policy")),
                    ),
            )
            .collect()
    };
    Ok(Evaluated {
        selections,
        document,
        plan: Plan {
            profile: profile.name,
            profile_identity: profile.identity(),
            enforcement: LOCAL_V1_ENFORCEMENT,
            entries,
            protected,
        },
    })
}

enum Source<'a> {
    Document(&'a Binding),
    Flag(&'a Flag),
}

/// The name a grant has in the resolved policy. Document grants keep theirs; a flag's grant
/// is named after its option and label, made unique against the document's names.
fn resolved_name(name: &str, document: Option<&Document>) -> String {
    let Some(rest) = name.strip_prefix("--") else {
        return name.to_owned();
    };
    let base = rest.replace(' ', "-");
    let taken = |candidate: &str| document.is_some_and(|d| d.grants.contains_key(candidate));
    let mut candidate = base.clone();
    let mut suffix = 2;
    while taken(&candidate) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

/// A grant's table in the resolved policy: as written, with a file grant's root made
/// absolute; a flag's grant is written out in full.
fn resolved_table(mut raw: toml::Table, entry: &PlanEntry) -> toml::Table {
    if raw.is_empty() {
        raw.insert("kind".into(), toml::Value::String(entry.kind.into()));
        raw.insert(
            "actions".into(),
            toml::Value::Array(
                entry
                    .actions
                    .iter()
                    .map(|a| toml::Value::String((*a).into()))
                    .collect(),
            ),
        );
        if entry.scope == Some("folder tree") {
            raw.insert("recursive".into(), toml::Value::Boolean(true));
        }
    }
    if let (Some(resource), Some(_)) = (&entry.resource, entry.scope) {
        raw.insert("root".into(), toml::Value::String(resource.clone()));
    }
    raw
}

/// The document's environment, Security, provider and HTTP client grants in the existing
/// manifest form, for the checks that compare grants with one another.
fn flattened(document: &Document) -> toml::Table {
    let mut flat = toml::Table::new();
    for (name, spec) in &document.grants {
        let table = match &spec.body {
            Body::Existing { table, .. } => table.clone(),
            Body::Environment { names, snapshot } => {
                let mut table = toml::Table::new();
                table.insert("kind".into(), toml::Value::String("environment".into()));
                table.insert(
                    "names".into(),
                    toml::Value::Array(names.iter().cloned().map(toml::Value::String).collect()),
                );
                let bytes = snapshot.unwrap_or(LOCAL_V1.maximum_snapshot_bytes);
                table.insert(
                    "maximum_bytes".into(),
                    toml::Value::Integer(i64::try_from(bytes).unwrap_or(i64::MAX)),
                );
                table
            }
            Body::HttpClient(policy) => {
                let mut table = toml::Table::new();
                table.insert("kind".into(), toml::Value::String("http-client".into()));
                table.insert(
                    "credential_envs".into(),
                    toml::Value::Array(
                        policy
                            .credentials
                            .iter()
                            .map(|credential| {
                                toml::Value::String(credential.credential_env.clone())
                            })
                            .collect(),
                    ),
                );
                table
            }
            _ => continue,
        };
        flat.insert(name.clone(), toml::Value::Table(table));
    }
    flat
}

fn usize_of(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

#[allow(clippy::too_many_arguments)]
fn resolve(
    name: &str,
    ty: &str,
    origin: Origin,
    body: Body,
    profile: &Profile,
    base: Option<&Path>,
    working_directory: &Path,
    flag: Option<&Flag>,
    flat: &toml::Table,
) -> Result<Resolved, HostError> {
    // A flag selects a resource only; every limit it carries is the profile's.
    let set = |value: Option<u64>| {
        if value.is_some() {
            LimitOrigin::Policy
        } else {
            LimitOrigin::Profile
        }
    };
    let total = |value: Option<u64>| PlanLimit {
        name: "",
        value: value.map_or(LimitValue::NoTotal, LimitValue::AtMost),
        origin: set(value),
    };
    let mut entry = PlanEntry {
        label: String::new(),
        grant: name.to_owned(),
        origin,
        kind: body.kind_name(),
        resource: None,
        scope: None,
        actions: Vec::new(),
        details: Vec::new(),
        limits: Vec::new(),
        lifetime_seconds: None,
        broad: Vec::new(),
        absent: None,
    };
    let mut calls = None;
    let mut console = None;
    let request = |kind, root, maximum, persistence, file_policy| Request {
        file_policy,
        provider: None,
        name: name.to_owned(),
        kind,
        root,
        maximum,
        persistence,
    };
    let mut environment = None;
    let mut http = None;
    let mut http_server = None;
    let mut database = None;
    let mut security = None;
    let request = match body {
        Body::File {
            write,
            root,
            actions,
            recursive,
            persistence,
            limits,
        } => {
            let (path, relative_base) = match flag {
                Some(flag) => (flag.path.clone(), Some(working_directory)),
                None => (PathBuf::from(&root), base),
            };
            let (resolved, scope) =
                resolve_file(name, &path, relative_base, write, recursive, flag.is_some())?;
            let actions = match flag {
                Some(_) if write => Actions::CREATE.union(Actions::REPLACE),
                Some(_) if scope == Scope::Exact => Actions::READ.union(Actions::INSPECT),
                Some(_) => Actions::ALL_READ,
                None => actions,
            };
            entry.resource = Some(
                resolved
                    .to_str()
                    .ok_or_else(|| {
                        HostError::request(
                            name,
                            "root",
                            "Name a root whose absolute path is UTF-8; launch policies hold UTF-8 text.",
                        )
                    })?
                    .to_owned(),
            );
            entry.scope = Some(match scope {
                Scope::Exact => "file",
                Scope::Tree => "folder tree",
                Scope::Direct => "folder entries",
            });
            entry.actions = actions.names();
            if scope == Scope::Tree {
                entry.broad.push("the whole folder tree");
            }
            if resolved == Path::new("/")
                || std::env::var_os("HOME").is_some_and(|home| resolved == Path::new(&home))
            {
                entry.broad.push("a home folder or the file system root");
            }
            let entries = limits.entries.unwrap_or(profile.maximum_entries);
            let policy = Policy {
                maximum_entries: usize_of(entries),
                actions,
                scope,
                bounded_streams: false,
                maximum_stream_bytes: if write { None } else { limits.stream },
                read_total: if write { None } else { limits.read_total },
            };
            if write {
                entry.limits.push(PlanLimit {
                    name: "maximum_write_bytes",
                    ..total(limits.write_total)
                });
                entry.limits.push(PlanLimit {
                    name: "maximum_entries",
                    value: LimitValue::AtMost(entries),
                    origin: set(limits.entries),
                });
                request(
                    Kind::FileWrite,
                    Some(resolved),
                    limits.write_total.map_or(usize::MAX, usize_of),
                    persistence.unwrap_or(Persistence::Written),
                    Some(policy),
                )
            } else {
                let buffered = limits
                    .buffered
                    .unwrap_or(profile.maximum_buffered_read_bytes);
                entry.limits.push(PlanLimit {
                    name: "maximum_read_bytes",
                    ..total(limits.read_total)
                });
                entry.limits.push(PlanLimit {
                    name: "maximum_buffered_read_bytes",
                    value: LimitValue::AtMost(buffered),
                    origin: set(limits.buffered),
                });
                if let Some(stream) = limits.stream {
                    entry.limits.push(PlanLimit {
                        name: "maximum_stream_bytes",
                        value: LimitValue::AtMost(stream),
                        origin: LimitOrigin::Policy,
                    });
                }
                entry.limits.push(PlanLimit {
                    name: "maximum_entries",
                    value: LimitValue::AtMost(entries),
                    origin: set(limits.entries),
                });
                request(
                    Kind::FileRead,
                    Some(resolved),
                    usize_of(buffered),
                    Persistence::Written,
                    Some(policy),
                )
            }
        }
        Body::Console {
            actions,
            write_total,
        } => {
            entry.actions = actions.names();
            console = Some(actions);
            entry.limits.push(PlanLimit {
                name: "maximum_write_bytes",
                ..total(write_total)
            });
            request(
                Kind::Console,
                None,
                write_total.map_or(usize::MAX, usize_of),
                Persistence::Written,
                None,
            )
        }
        Body::State { cells } => {
            let value = cells.unwrap_or(profile.maximum_cells);
            entry.limits.push(PlanLimit {
                name: "maximum_cells",
                value: LimitValue::AtMost(value),
                origin: set(cells),
            });
            request(
                Kind::State,
                None,
                usize_of(value),
                Persistence::Written,
                None,
            )
        }
        Body::Task { tasks } => {
            let value = tasks.unwrap_or(profile.maximum_tasks);
            entry.limits.push(PlanLimit {
                name: "maximum_tasks",
                value: LimitValue::AtMost(value),
                origin: set(tasks),
            });
            request(
                Kind::TaskAuthority,
                None,
                usize_of(value),
                Persistence::Written,
                None,
            )
        }
        Body::Clock => request(Kind::Clock, None, 1, Persistence::Written, None),
        Body::HttpServer(policy, specified) => {
            use crate::http_server_policy::ServerLimits;
            let mut policy = *policy;
            if let Some(tls) = &mut policy.tls {
                for path in [&mut tls.certificate, &mut tls.key] {
                    if path.is_relative() {
                        *path = base
                            .ok_or_else(|| {
                                HostError::request(
                                    name,
                                    "tls",
                                    "Use absolute TLS paths for a policy supplied by descriptor.",
                                )
                            })?
                            .join(&*path);
                    }
                }
            }
            entry.resource = Some(
                policy
                    .listen
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            entry.actions = vec!["listen", "respond"];
            entry.details.push((
                "peers",
                policy.peers[0]
                    .classes
                    .iter()
                    .map(|c| c.name().to_owned())
                    .chain(
                        policy.peers[0]
                            .cidrs
                            .iter()
                            .map(|c| format!("{}/{}", c.address, c.prefix)),
                    )
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
            entry.details.push((
                "tls",
                policy.tls.as_ref().map_or_else(
                    || "plain HTTP".into(),
                    |tls| {
                        format!(
                            "certificate {}; key {}",
                            tls.certificate.display(),
                            tls.key.display()
                        )
                    },
                ),
            ));
            entry
                .details
                .push(("compression", policy.compress.to_string()));
            for (field, value) in ServerLimits::FIELD_NAMES.iter().zip(policy.limits.values()) {
                entry.limits.push(PlanLimit {
                    name: field,
                    value: value.map_or(LimitValue::NoTotal, LimitValue::AtMost),
                    origin: if specified.contains(field) {
                        LimitOrigin::Policy
                    } else {
                        LimitOrigin::Profile
                    },
                });
            }
            http_server = Some(policy);
            request(Kind::HttpServer, None, 1, Persistence::Accepted, None)
        }
        Body::HttpClient(policy) => {
            use crate::http_policy::*;
            entry.resource = Some(match &policy.origins {
                Origins::Any => "any origin".to_owned(),
                Origins::Listed(origins) => origins
                    .iter()
                    .map(Origin::text)
                    .collect::<Vec<_>>()
                    .join(", "),
            });
            if policy.origins == Origins::Any {
                entry.broad.push("any origin");
            }
            let mut actions = Vec::new();
            if policy.actions.request {
                actions.push("request");
            }
            if policy.actions.send_body {
                actions.push("send-body");
            }
            if policy.actions.receive_body {
                actions.push("receive-body");
            }
            entry.actions = actions;
            entry.details = http_details(&policy);
            entry.limits.push(PlanLimit {
                name: "maximum_upload_bytes",
                ..total(policy.limits.upload_total)
            });
            entry.limits.push(PlanLimit {
                name: "maximum_download_bytes",
                ..total(policy.limits.download_total)
            });
            for (field, set_value, profile_value) in [
                (
                    "maximum_buffered_response_bytes",
                    policy.limits.buffered_response,
                    PROFILE_BUFFERED_RESPONSE_BYTES,
                ),
                (
                    "maximum_active_requests",
                    policy.limits.active,
                    PROFILE_ACTIVE_REQUESTS,
                ),
                (
                    "maximum_pending_requests",
                    policy.limits.pending,
                    PROFILE_PENDING_REQUESTS,
                ),
            ] {
                entry.limits.push(PlanLimit {
                    name: field,
                    value: LimitValue::AtMost(set_value.unwrap_or(profile_value)),
                    origin: set(set_value),
                });
            }
            http = Some((*policy).clone());
            request(Kind::HttpClient, None, 1, Persistence::Accepted, None)
        }
        Body::Database(policy) => {
            use crate::database_policy::*;
            let mut policy = *policy;
            let root = resolve_folder(name, &policy.root, base)?;
            entry.resource = Some(root.to_str().map(str::to_owned).ok_or_else(|| {
                HostError::request(
                    name,
                    "root",
                    "Name a root whose absolute path is UTF-8; launch policies hold UTF-8 text.",
                )
            })?);
            policy.root = root.clone();
            if policy.databases == Databases::Any {
                entry.broad.push("any database in the folder");
            }
            let actions = &policy.actions;
            entry.actions = [
                (actions.read, "read"),
                (actions.write, "write"),
                (actions.create, "create"),
                (actions.migrate, "migrate"),
            ]
            .into_iter()
            .filter_map(|(held, name)| held.then_some(name))
            .collect();
            entry.details = vec![
                ("driver", policy.driver.name().to_owned()),
                (
                    "databases",
                    match &policy.databases {
                        Databases::Any => "any valid name in the folder".to_owned(),
                        Databases::Listed(names) => names.join(", "),
                    },
                ),
            ];
            let limits = policy.limits;
            for (field, set_value, profile_value) in [
                (
                    "maximum_live_leases",
                    limits.live_leases,
                    PROFILE_LIVE_LEASES,
                ),
                ("maximum_waiters", limits.waiters, PROFILE_WAITERS),
                (
                    "maximum_native_bytes",
                    limits.native_bytes,
                    PROFILE_NATIVE_BYTES,
                ),
            ] {
                entry.limits.push(PlanLimit {
                    name: field,
                    value: LimitValue::AtMost(set_value.unwrap_or(profile_value)),
                    origin: set(set_value),
                });
            }
            for (field, value) in [
                ("maximum_storage_bytes", limits.storage_total),
                ("maximum_operations", limits.operations_total),
                ("maximum_work", limits.work_total),
                ("maximum_rows", limits.rows),
                ("maximum_result_bytes", limits.result_bytes),
            ] {
                entry.limits.push(PlanLimit {
                    name: field,
                    ..total(value)
                });
            }
            database = Some(policy);
            request(Kind::Database, Some(root), 1, Persistence::Written, None)
        }
        Body::ApplicationUrls { root, url_bytes } => {
            let value = url_bytes.unwrap_or(profile.maximum_url_bytes);
            rava_format::markup::namespace(&root).map_err(|_| {
                HostError::request(
                    name,
                    "root",
                    "Use a namespace such as `/app/`: start and end with `/`, stay within the root, and omit whitespace, controls, backslashes, percent escapes, queries and fragments.",
                )
            })?;
            entry.resource = Some(root.clone());
            entry.limits.push(PlanLimit {
                name: "maximum_url_bytes",
                value: LimitValue::AtMost(value),
                origin: set(url_bytes),
            });
            request(
                Kind::ApplicationUrls,
                Some(PathBuf::from(root)),
                usize_of(value),
                Persistence::Written,
                None,
            )
        }
        Body::Environment { names, snapshot } => {
            let value = snapshot.unwrap_or(profile.maximum_snapshot_bytes);
            let table = flat
                .get(name)
                .and_then(toml::Value::as_table)
                .cloned()
                .unwrap_or_default();
            let checked = crate::environment::manifest_request(name, ty, &table, flat)?;
            entry.resource = Some(names.join(", "));
            entry.limits.push(PlanLimit {
                name: "maximum_snapshot_bytes",
                value: LimitValue::AtMost(value),
                origin: set(snapshot),
            });
            let maximum = checked.maximum_bytes;
            environment = Some(checked);
            request(
                Kind::Environment,
                None,
                maximum,
                Persistence::Accepted,
                None,
            )
        }
        Body::Existing {
            kind,
            table,
            limits,
        } => {
            for (field, value) in &limits {
                entry.limits.push(PlanLimit {
                    name: field,
                    value: *value,
                    origin: LimitOrigin::Policy,
                });
                if *value == LimitValue::Unlimited {
                    entry.broad.push("an unlimited metered counter");
                }
            }
            if kind == Kind::ProviderGrant {
                calls = limits
                    .iter()
                    .find(|(field, _)| *field == "maximum_calls")
                    .and_then(|(_, value)| value.finite());
                let mut grants = serde_json::Map::new();
                grants.insert(
                    name.to_owned(),
                    serde_json::to_value(&table).map_err(|error| {
                        HostError::internal("read provider configuration", error.to_string())
                    })?,
                );
                let doc = serde_json::json!({ "grants": grants });
                let provider = rava_services::provider::ProviderRequest::from_manifest(&doc, name)?;
                Request {
                    file_policy: None,
                    name: name.to_owned(),
                    kind: Kind::ProviderGrant,
                    root: None,
                    maximum: provider.maximum_bytes,
                    persistence: Persistence::Written,
                    provider: Some(provider),
                }
            } else {
                security = Some(crate::security::manifest_request(
                    name, ty, kind, &table, flat,
                )?);
                request(kind, None, 1, Persistence::Accepted, None)
            }
        }
    };
    Ok(Resolved {
        request,
        environment,
        security,
        calls,
        console,
        http,
        http_server,
        database,
        entry,
    })
}

/// A database grant's root: an existing folder, resolved against the policy's folder and pinned
/// to its absolute path.
fn resolve_folder(name: &str, root: &Path, base: Option<&Path>) -> Result<PathBuf, HostError> {
    let joined = if root.is_absolute() {
        root.to_path_buf()
    } else {
        base.ok_or_else(|| {
            HostError::request(
                name,
                "root",
                "A policy read from a descriptor has no folder, so its roots must be absolute paths.",
            )
        })?
        .join(root)
    };
    match std::fs::metadata(&joined) {
        Ok(meta) if meta.is_dir() => std::fs::canonicalize(&joined)
            .map_err(|error| HostError::io("resolve the grant root", Some(&joined), &error)),
        Ok(_) => Err(HostError::request(
            name,
            "root",
            "A database grant's root is the folder that holds its database files.",
        )),
        Err(error) => Err(HostError::io(
            "resolve the grant root",
            Some(&joined),
            &error,
        )),
    }
}

/// Resolves a file grant's root to an absolute path and its scope. A folder is a tree, or
/// its own entries when `recursive = false`; a file, or a file still to be written, is exact.
fn resolve_file(
    name: &str,
    path: &Path,
    base: Option<&Path>,
    write: bool,
    recursive: Option<bool>,
    from_flag: bool,
) -> Result<(PathBuf, Scope), HostError> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.ok_or_else(|| {
            HostError::request(
                name,
                "root",
                "A policy read from a descriptor has no folder, so its roots must be absolute paths.",
            )
        })?
        .join(path)
    };
    let refuse = |requirement: &str| HostError::request(name, "root", requirement);
    match std::fs::metadata(&joined) {
        Ok(meta) if meta.is_dir() => {
            let scope = match (from_flag, recursive) {
                (true, _) | (false, Some(true)) => Scope::Tree,
                (false, Some(false)) => Scope::Direct,
                (false, None) => {
                    return Err(refuse(
                        "This root is a folder: set `recursive = true` for its whole tree or `false` for its own entries.",
                    ));
                }
            };
            let canonical = std::fs::canonicalize(&joined)
                .map_err(|error| HostError::io("resolve the grant root", Some(&joined), &error))?;
            Ok((canonical, scope))
        }
        Ok(meta) if meta.is_file() => {
            if recursive.is_some() {
                return Err(refuse(
                    "This root is a file: remove `recursive`, which applies only to folders.",
                ));
            }
            let canonical = std::fs::canonicalize(&joined)
                .map_err(|error| HostError::io("resolve the grant root", Some(&joined), &error))?;
            Ok((canonical, Scope::Exact))
        }
        Ok(_) => Err(refuse(
            "Name a regular file or a folder; this root is neither.",
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && write => {
            if recursive.is_some() {
                return Err(refuse(
                    "This root does not exist yet, so it is a file to be written: remove `recursive`.",
                ));
            }
            let parent = joined
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let file_name = joined
                .file_name()
                .ok_or_else(|| refuse("Name a file to be written, or an existing folder."))?;
            let canonical = std::fs::canonicalize(parent).map_err(|error| {
                HostError::io("resolve the grant root's folder", Some(parent), &error)
            })?;
            if !canonical.is_dir() {
                return Err(refuse("The folder of a file to be written must exist."));
            }
            Ok((canonical.join(file_name), Scope::Exact))
        }
        Err(error) => Err(HostError::io(
            "resolve the grant root",
            Some(&joined),
            &error,
        )),
    }
}

/// JSON text with object keys in byte order: the form identities are computed over.
pub(crate) fn canonical_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let fields: Vec<String> = keys
                .into_iter()
                .map(|key| {
                    format!(
                        "{}:{}",
                        serde_json::Value::String(key.clone()),
                        canonical_json(&map[key])
                    )
                })
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        serde_json::Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(canonical_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => other.to_string(),
    }
}

/// An HTTP grant's rows in the plan, so the grant is shown in full.
fn http_details(policy: &crate::http_policy::HttpPolicy) -> Vec<(&'static str, String)> {
    use crate::http_policy::*;
    let joined = |items: Vec<String>| items.join(", ");
    let mut rows = vec![
        (
            "schemes",
            joined(policy.schemes.iter().map(|s| s.name().to_owned()).collect()),
        ),
        (
            "ports",
            policy.ports.as_ref().map_or_else(
                || "each origin's own port".to_owned(),
                |ports| joined(ports.iter().map(u16::to_string).collect()),
            ),
        ),
        (
            "methods",
            joined(policy.methods.iter().map(|m| m.name().to_owned()).collect()),
        ),
        (
            "paths",
            policy
                .paths
                .as_ref()
                .map_or_else(|| "every path".to_owned(), |paths| joined(paths.clone())),
        ),
    ];
    let mut addresses: Vec<String> = policy
        .address_classes
        .iter()
        .map(|class| class.name().to_owned())
        .collect();
    addresses.extend(
        policy
            .address_cidrs
            .iter()
            .map(|cidr| format!("{}/{}", cidr.address, cidr.prefix)),
    );
    rows.push(("addresses", joined(addresses)));
    let transport = &policy.transport;
    rows.push(("transport", format!("{} connections; {} pooled origins; {} idle per origin for {} seconds; encoded response bound {} bytes; decompress {}",
        transport.connections, transport.pool_origins, transport.idle_connections, transport.idle_seconds, transport.encoded_response_bytes, transport.decompress)));
    if let Some(proxy) = &transport.proxy {
        rows.push((
            "proxy",
            format!(
                "{}; classes [{}]; CIDRs [{}]; credential {}; IP-pinned CONNECT",
                proxy.origin.text(),
                proxy
                    .address_classes
                    .iter()
                    .map(|c| c.name())
                    .collect::<Vec<_>>()
                    .join(", "),
                proxy
                    .address_cidrs
                    .iter()
                    .map(|c| format!("{}/{}", c.address, c.prefix))
                    .collect::<Vec<_>>()
                    .join(", "),
                proxy
                    .credential_env
                    .as_ref()
                    .map_or("none".into(), |name| format!("${name}"))
            ),
        ));
    }
    rows.push((
        "trust",
        match &policy.tls_trust {
            TlsTrust::Public => "public roots (webpki-roots 1.0.9)".to_owned(),
            TlsTrust::Certificates(path) => format!("certificates from {}", path.display()),
        },
    ));
    for credential in &policy.credentials {
        let methods = credential.methods.as_ref().map_or_else(
            || "every granted method".to_owned(),
            |methods| joined(methods.iter().map(|m| m.name().to_owned()).collect()),
        );
        let paths = credential.paths.as_ref().map_or_else(
            || "every granted path".to_owned(),
            |paths| joined(paths.clone()),
        );
        rows.push((
            "adds",
            format!(
                "`{}` from ${} to {} ({methods}; {paths})",
                credential.header,
                credential.credential_env,
                credential.origin.text()
            ),
        ));
    }
    rows
}

#[cfg(test)]
mod tests;

fn server_table(policy: &crate::http_server_policy::HttpServerPolicy) -> toml::Table {
    use toml::Value;
    let mut raw = toml::Table::new();
    raw.insert("kind".into(), Value::String("http-server".into()));
    raw.insert(
        "listen".into(),
        Value::Array(
            policy
                .listen
                .iter()
                .map(|a| Value::String(a.to_string()))
                .collect(),
        ),
    );
    let scope = &policy.peers[0];
    raw.insert(
        "peers".into(),
        Value::Array(
            scope
                .classes
                .iter()
                .map(|c| c.name().to_owned())
                .chain(
                    scope
                        .cidrs
                        .iter()
                        .map(|c| format!("{}/{}", c.address, c.prefix)),
                )
                .map(Value::String)
                .collect(),
        ),
    );
    raw.insert("compress".into(), Value::Boolean(policy.compress));
    for (field, value) in crate::http_server_policy::ServerLimits::FIELD_NAMES
        .iter()
        .zip(policy.limits.values())
    {
        if let Some(value) = value {
            raw.insert(
                (*field).into(),
                Value::Integer(i64::try_from(value).expect("policy integer")),
            );
        }
    }
    if let Some(tls) = &policy.tls {
        raw.insert(
            "tls".into(),
            Value::Table(toml::Table::from_iter([
                (
                    "certificate".into(),
                    Value::String(tls.certificate.to_string_lossy().into()),
                ),
                (
                    "key".into(),
                    Value::String(tls.key.to_string_lossy().into()),
                ),
            ])),
        );
    }
    raw
}
