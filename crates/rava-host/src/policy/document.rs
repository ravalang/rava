//! Reading a schema 2 launch document into typed grants. Every refusal carries the
//! document's name and the byte range of the field it is about.
use super::{
    LimitValue,
    profile::{LOCAL_V1, Profile},
};
use crate::{
    HostError, Kind, Persistence, console::ConsoleActions, files::Actions,
    toml_locations::Locations,
};
use rava_source::diagnostic::{FactValue, Reason};
use std::collections::BTreeMap;
use toml::{Table, Value};

/// A launch document as the runner supplied it.
#[derive(Clone, Debug)]
pub struct DocumentInput {
    /// How the plan and diagnostics name it, usually its path.
    pub name: String,
    pub text: String,
    /// The folder relative roots resolve against: the document's parent. A document read
    /// from a descriptor has none, so its roots must be absolute.
    pub base: Option<std::path::PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Binding {
    Grant(String),
    Absent,
}

#[derive(Clone, Debug)]
pub(super) struct Document {
    pub profile: Profile,
    pub bindings: Vec<(String, Binding)>,
    pub grants: BTreeMap<String, GrantSpec>,
    /// The deployment's own destinations that no grant of this launch may reach, added to the
    /// host's pinned table.
    pub protected: crate::http_policy::Protected,
}

#[derive(Clone, Debug)]
pub(super) struct GrantSpec {
    pub line: usize,
    pub body: Body,
    /// Seconds the grant lasts from launch; `None` is the launch session.
    pub lifetime_seconds: Option<u64>,
    /// The grant's table as written, for the resolved policy `rava launch` passes on.
    pub raw: Table,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FileLimits {
    pub read_total: Option<u64>,
    pub write_total: Option<u64>,
    pub buffered: Option<u64>,
    /// The bytes one opened stream may read; `None` lets a stream run to the end.
    pub stream: Option<u64>,
    pub entries: Option<u64>,
}

#[derive(Clone, Debug)]
pub(super) enum Body {
    File {
        write: bool,
        root: String,
        actions: Actions,
        recursive: Option<bool>,
        persistence: Option<Persistence>,
        limits: FileLimits,
    },
    Console {
        actions: ConsoleActions,
        write_total: Option<u64>,
    },
    State {
        cells: Option<u64>,
    },
    Task {
        tasks: Option<u64>,
    },
    Clock,
    Environment {
        names: Vec<String>,
        snapshot: Option<u64>,
    },
    ApplicationUrls {
        root: String,
        url_bytes: Option<u64>,
    },
    HttpClient(Box<crate::http_policy::HttpPolicy>),
    HttpServer(
        Box<crate::http_server_policy::HttpServerPolicy>,
        Vec<&'static str>,
    ),
    Database(Box<crate::database_policy::DatabasePolicy>),
    /// Entropy, secret, secret-export and provider grants keep their existing meaning: the
    /// document's fields are translated to the existing manifest form, which the existing
    /// parsers check. `limits` lists each counter as the plan shows it.
    Existing {
        kind: Kind,
        table: Table,
        limits: Vec<(&'static str, LimitValue)>,
    },
}

impl Body {
    /// The schema 2 spelling of the grant's kind.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::File { write: false, .. } => "file-read",
            Self::File { write: true, .. } => "file-write",
            Self::Console { .. } => "console",
            Self::State { .. } => "state",
            Self::Task { .. } => "task",
            Self::Clock => "clock",
            Self::Environment { .. } => "environment",
            Self::ApplicationUrls { .. } => "application_urls",
            Self::HttpClient(_) => "http-client",
            Self::HttpServer(..) => "http-server",
            Self::Database(_) => "database",
            Self::Existing { kind, .. } => match kind {
                Kind::Entropy => "entropy",
                Kind::Secret => "secret",
                Kind::SecretExport => "secret-export",
                _ => "provider",
            },
        }
    }
}

/// The host kinds schema 2 accepts, by spelling.
pub(super) const KINDS: [&str; 15] = [
    "file-read",
    "file-write",
    "console",
    "state",
    "task",
    "clock",
    "environment",
    "application_urls",
    "entropy",
    "secret",
    "secret-export",
    "provider",
    "http-client",
    "http-server",
    "database",
];

/// Counters stored as an unsigned 64-bit value; `"unlimited"` is the largest TOML integer,
/// which no launch can spend.
const UNLIMITED_COUNTER: i64 = i64::MAX;

pub(super) struct Reader<'a> {
    input: &'a DocumentInput,
    selectors: usize,
}

impl<'a> Reader<'a> {
    pub fn new(input: &'a DocumentInput) -> Self {
        Self {
            input,
            selectors: 0,
        }
    }

    /// A refusal about the field at `path`, located in the document.
    pub fn refuse(&self, path: &[&str], key: bool, headline: String, remedy: &str) -> HostError {
        let mut error = HostError::requirement(
            Reason::GrantRequest,
            "read the launch policy",
            headline,
            remedy,
        );
        self.locate(&mut error, path, key);
        error
    }

    pub fn locate(&self, error: &mut HostError, path: &[&str], key: bool) {
        let path: Vec<String> = path.iter().map(|p| (*p).to_owned()).collect();
        let range =
            Locations::parse(&self.input.text, std::slice::from_ref(&path)).range(&path, key);
        error.fact(FactValue::Source {
            name: self.input.name.clone(),
            byte_offset: range.as_ref().map(|r| r.start),
            byte_length: range.as_ref().map(|r| r.len()),
        });
    }

    fn line(&self, path: &[&str]) -> usize {
        let path: Vec<String> = path.iter().map(|p| (*p).to_owned()).collect();
        Locations::parse(&self.input.text, std::slice::from_ref(&path))
            .range(&path, true)
            .map_or(1, |r| self.input.text[..r.start].matches('\n').count() + 1)
    }

    pub fn read(mut self) -> Result<Document, HostError> {
        let profile_bounds = LOCAL_V1;
        if self.input.text.len() > profile_bounds.maximum_policy_bytes {
            return Err(HostError::limit(
                "read the launch policy",
                "launch policy bytes",
                profile_bounds.maximum_policy_bytes,
                self.input.text.len(),
            ));
        }
        let table: Table = self.input.text.parse().map_err(|error: toml::de::Error| {
            let mut e = HostError::requirement(
                Reason::GrantRequest,
                "read the launch policy",
                "The launch policy is not valid TOML.",
                "Correct the policy's syntax; keys may appear only once.",
            );
            e.fact(FactValue::Syntax {
                expected: vec!["TOML 1.0".into()],
                found: error.message().into(),
            });
            e.fact(FactValue::Source {
                name: self.input.name.clone(),
                byte_offset: error.span().map(|s| s.start),
                byte_length: error.span().map(|s| s.len()),
            });
            e
        })?;
        if depth(&Value::Table(table.clone())) > profile_bounds.maximum_nesting {
            return Err(self.refuse(
                &[],
                false,
                format!(
                    "The launch policy nests tables and arrays more than {} levels deep.",
                    profile_bounds.maximum_nesting
                ),
                "Flatten the policy; grants need two levels and their limits a third.",
            ));
        }
        self.known(
            &table,
            &[],
            &[
                "schema",
                "profile",
                "bindings",
                "grants",
                "protected_destinations",
            ],
        )?;
        match table.get("schema") {
            Some(Value::Integer(2)) => {}
            Some(value) => {
                return Err(self.refuse(
                    &["schema"],
                    false,
                    format!("This launcher reads schema 2, not {value}."),
                    "Set `schema = 2`. Manifests with `[grants]` are read with `--manifest` and `--grant` instead.",
                ));
            }
            None => {
                return Err(self.refuse(
                    &[],
                    false,
                    "The launch policy has no `schema`.".into(),
                    "Start the policy with `schema = 2`.",
                ));
            }
        }
        let profile = match table.get("profile") {
            Some(Value::String(name)) if name == "local-v1" => LOCAL_V1,
            Some(Value::String(name)) if name == "confined-v1" => {
                return Err(self.refuse(
                    &["profile"],
                    false,
                    "This host offers no confined execution, so `confined-v1` is unavailable."
                        .into(),
                    "Choose `local-v1`, which trusts the Rava runtime and its native closure, or run the program under another qualified host.",
                ));
            }
            Some(value) => {
                return Err(self.refuse(
                    &["profile"],
                    false,
                    format!("`{value}` is not a host profile this launcher installs."),
                    "Choose `local-v1`.",
                ));
            }
            None => {
                return Err(self.refuse(
                    &[],
                    false,
                    "The launch policy has no `profile`.".into(),
                    "Add `profile = \"local-v1\"`; a profile supplies bounds and never grants a resource.",
                ));
            }
        };
        let empty = Table::new();
        let bindings_table = match table.get("bindings") {
            Some(Value::Table(t)) => t,
            Some(_) => return Err(self.wrong(&["bindings"], "a table of entry labels")),
            None => &empty,
        };
        if bindings_table.len() > profile.maximum_bindings {
            return Err(HostError::limit(
                "read the launch policy",
                "entry bindings",
                profile.maximum_bindings,
                bindings_table.len(),
            ));
        }
        let mut bindings = Vec::new();
        for (label, value) in bindings_table {
            let binding = match value {
                Value::String(name) if !name.is_empty() => Binding::Grant(name.clone()),
                Value::Boolean(false) => Binding::Absent,
                _ => {
                    return Err(self.refuse(
                        &["bindings", label],
                        false,
                        format!("The binding for `{label}` is neither a grant name nor `false`."),
                        "Bind each entry label to a grant name, or to `false` to leave an optional input absent.",
                    ));
                }
            };
            bindings.push((label.clone(), binding));
        }
        let grants_table = match table.get("grants") {
            Some(Value::Table(t)) => t,
            Some(_) => return Err(self.wrong(&["grants"], "a table of named grants")),
            None => &empty,
        };
        if grants_table.len() > profile.maximum_grants {
            return Err(HostError::limit(
                "read the launch policy",
                "named grants",
                profile.maximum_grants,
                grants_table.len(),
            ));
        }
        let mut grants = BTreeMap::new();
        for (name, value) in grants_table {
            if name.starts_with("--") {
                return Err(self.refuse(
                    &["grants", name],
                    true,
                    format!("The grant name `{name}` begins with `--`."),
                    "Rename the grant; names beginning with `--` are reserved for grants given by launch flags.",
                ));
            }
            let Value::Table(grant) = value else {
                return Err(self.wrong(&["grants", name], "a grant table"));
            };
            let lifetime_seconds = self.lifetime(name, grant)?;
            let mut fields = grant.clone();
            fields.remove("lifetime_seconds");
            let body = self.grant(name, &fields, &profile)?;
            grants.insert(
                name.clone(),
                GrantSpec {
                    line: self.line(&["grants", name]),
                    body,
                    lifetime_seconds,
                    raw: grant.clone(),
                },
            );
        }
        for (label, binding) in &bindings {
            if let Binding::Grant(name) = binding
                && !grants.contains_key(name)
            {
                let mut error = self.refuse(
                    &["bindings", label],
                    false,
                    format!("`{label}` is bound to `{name}`, which this policy does not define."),
                    "Bind the label to a grant defined under `[grants]`.",
                );
                error.fact(FactValue::Alternatives {
                    namespace: "grant".into(),
                    owner: Some(label.clone()),
                    names: grants.keys().cloned().collect(),
                });
                return Err(error);
            }
        }
        let mut protected = crate::http_policy::Protected::default();
        for (index, text) in self
            .texts(&table, &[], "protected_destinations")?
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            match crate::http_policy::Cidr::parse(text) {
                Some(range) => protected.ranges.push(range),
                None if !text.is_empty() && !text.contains(['/', ':', ' ']) => {
                    protected.names.push(text.to_ascii_lowercase())
                }
                None => {
                    return Err(self.wrong(
                        &["protected_destinations", &index.to_string()],
                        "an address range or a host name",
                    ));
                }
            }
        }
        Ok(Document {
            profile,
            bindings,
            grants,
            protected,
        })
    }

    fn known(&self, table: &Table, path: &[&str], allowed: &[&str]) -> Result<(), HostError> {
        if let Some(key) = table.keys().find(|key| !allowed.contains(&key.as_str())) {
            let mut at = path.to_vec();
            at.push(key);
            let mut error = self.refuse(
                &at,
                true,
                format!("`{key}` is not a field here."),
                "Remove the field; unknown fields are refused rather than ignored.",
            );
            error.fact(FactValue::Alternatives {
                namespace: "policy field".into(),
                owner: path.last().map(|s| (*s).to_owned()),
                names: allowed.iter().map(|s| (*s).to_owned()).collect(),
            });
            return Err(error);
        }
        Ok(())
    }

    fn wrong(&self, path: &[&str], expected: &str) -> HostError {
        self.refuse(
            path,
            false,
            format!("`{}` must be {expected}.", path.join(".")),
            "Correct the value's type.",
        )
    }

    fn text(&self, table: &Table, path: &[&str], field: &str) -> Result<Option<String>, HostError> {
        let mut at = path.to_vec();
        at.push(field);
        match table.get(field) {
            None => Ok(None),
            Some(Value::String(text)) if text.len() <= LOCAL_V1.maximum_text_bytes => {
                Ok(Some(text.clone()))
            }
            Some(Value::String(_)) => Err(self.refuse(
                &at,
                false,
                format!(
                    "`{field}` is longer than {} bytes.",
                    LOCAL_V1.maximum_text_bytes
                ),
                "Shorten the value.",
            )),
            Some(_) => Err(self.wrong(&at, "a String")),
        }
    }

    fn required_text(
        &self,
        table: &Table,
        path: &[&str],
        field: &str,
    ) -> Result<String, HostError> {
        self.text(table, path, field)?
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                self.refuse(
                    path,
                    false,
                    format!(
                        "Grant `{}` needs a nonempty `{field}`.",
                        path.last().unwrap_or(&"")
                    ),
                    "Add the field; a resource that is not named is not granted.",
                )
            })
    }

    fn texts(
        &mut self,
        table: &Table,
        path: &[&str],
        field: &str,
    ) -> Result<Option<Vec<String>>, HostError> {
        let mut at = path.to_vec();
        at.push(field);
        let Some(value) = table.get(field) else {
            return Ok(None);
        };
        let Value::Array(items) = value else {
            return Err(self.wrong(&at, "a list of Strings"));
        };
        if items.len() > LOCAL_V1.maximum_selector_entries {
            return Err(HostError::limit(
                "read the launch policy",
                "selector entries",
                LOCAL_V1.maximum_selector_entries,
                items.len(),
            ));
        }
        self.selectors = self.selectors.saturating_add(items.len());
        if self.selectors > LOCAL_V1.maximum_selectors {
            return Err(HostError::limit(
                "read the launch policy",
                "selector entries in the policy",
                LOCAL_V1.maximum_selectors,
                self.selectors,
            ));
        }
        let mut texts = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            match item {
                Value::String(text) if text.len() <= LOCAL_V1.maximum_text_bytes => {
                    texts.push(text.clone())
                }
                _ => {
                    let index = index.to_string();
                    let mut item_at = at.clone();
                    item_at.push(&index);
                    return Err(self.wrong(&item_at, "a String"));
                }
            }
        }
        Ok(Some(texts))
    }

    /// A limit: a nonnegative integer is a finite limit; `"unlimited"` only where allowed.
    fn limit(
        &self,
        limits: &Table,
        path: &[&str],
        field: &str,
        rule: LimitRule,
    ) -> Result<Option<LimitValue>, HostError> {
        let mut at = path.to_vec();
        at.push(field);
        let value = match limits.get(field) {
            None => return Ok(None),
            Some(Value::Integer(n)) if *n >= 0 => LimitValue::AtMost(*n as u64),
            Some(Value::String(s)) if s == "unlimited" && rule == LimitRule::Metered => {
                LimitValue::Unlimited
            }
            Some(Value::String(s)) if s == "unlimited" => {
                return Err(self.refuse(
                    &at,
                    false,
                    format!("`{field}` cannot be \"unlimited\"."),
                    "Omit it to use no total or the profile's value, or set a nonnegative integer.",
                ));
            }
            Some(_) => {
                return Err(self.refuse(
                    &at,
                    false,
                    format!("`{field}` must be a nonnegative integer."),
                    "Use a whole number of the unit the field names.",
                ));
            }
        };
        if rule == LimitRule::Live && value == LimitValue::AtMost(0) {
            return Err(self.refuse(
                &at,
                false,
                format!("`{field}` must be at least 1."),
                "A live bound of zero would make the grant unusable; remove the grant instead.",
            ));
        }
        Ok(Some(value))
    }

    fn limits(&self, grant: &Table, name: &str, allowed: &[&str]) -> Result<Table, HostError> {
        match grant.get("limits") {
            None => Ok(Table::new()),
            Some(Value::Table(limits)) => {
                self.known(limits, &["grants", name, "limits"], allowed)?;
                Ok(limits.clone())
            }
            Some(_) => Err(self.wrong(&["grants", name, "limits"], "a table")),
        }
    }

    fn actions(
        &mut self,
        grant: &Table,
        name: &str,
        allowed: &[&'static str],
    ) -> Result<Actions, HostError> {
        let mut actions = Actions::NONE;
        for action in self.listed(grant, name, allowed, &["append", "watch"])? {
            actions = actions.union(Actions::named(action).expect("a file action"));
        }
        Ok(actions)
    }

    /// A grant's `actions`, each one of `allowed` and listed once. An action in `later` is
    /// refused as one this host does not implement yet.
    fn listed(
        &mut self,
        grant: &Table,
        name: &str,
        allowed: &[&'static str],
        later: &[&str],
    ) -> Result<Vec<&'static str>, HostError> {
        let path = ["grants", name];
        let Some(names) = self.texts(grant, &path, "actions")? else {
            return Err(self.refuse(
                &path,
                false,
                format!("Grant `{name}` lists no `actions`."),
                "List the allowed actions; an action that is not listed is not allowed.",
            ));
        };
        let mut listed: Vec<&'static str> = Vec::new();
        for (index, action) in names.iter().enumerate() {
            let index = index.to_string();
            if later.contains(&action.as_str()) {
                return Err(self.refuse(
                    &["grants", name, "actions", &index],
                    false,
                    format!("`{action}` is not implemented by this host."),
                    "Remove the action; it becomes available with the adapter that supports it.",
                ));
            }
            match allowed.iter().find(|a| **a == action.as_str()) {
                Some(named) if !listed.contains(named) => listed.push(named),
                Some(_) => {
                    return Err(self.refuse(
                        &["grants", name, "actions", &index],
                        false,
                        format!("`{action}` is listed twice."),
                        "List each action once.",
                    ));
                }
                None => {
                    let mut error = self.refuse(
                        &["grants", name, "actions", &index],
                        false,
                        format!("`{action}` is not an action of this grant kind."),
                        "Use only this kind's actions.",
                    );
                    error.fact(FactValue::Alternatives {
                        namespace: "action".into(),
                        owner: Some(name.to_owned()),
                        names: allowed.iter().map(|s| (*s).to_owned()).collect(),
                    });
                    return Err(error);
                }
            }
        }
        Ok(listed)
    }

    /// A grant's `lifetime_seconds`: whole seconds from the launch, from 1 to 4,294,967,295.
    fn lifetime(&self, name: &str, grant: &Table) -> Result<Option<u64>, HostError> {
        if grant.contains_key("lifetime") {
            return Err(self.refuse(
                &["grants", name, "lifetime"],
                true,
                "A grant's lifetime is spelled `lifetime_seconds`.".into(),
                "Give the lifetime in whole seconds as `lifetime_seconds`.",
            ));
        }
        match grant.get("lifetime_seconds") {
            None => Ok(None),
            Some(Value::Integer(seconds)) if (1..=i64::from(u32::MAX)).contains(seconds) => {
                Ok(Some(*seconds as u64))
            }
            Some(_) => Err(self.wrong(
                &["grants", name, "lifetime_seconds"],
                "a whole number of seconds from 1 to 4294967295",
            )),
        }
    }

    fn grant(&mut self, name: &str, grant: &Table, profile: &Profile) -> Result<Body, HostError> {
        let path = ["grants", name];
        let kind = match grant.get("kind") {
            Some(Value::String(kind)) if KINDS.contains(&kind.as_str()) => kind.clone(),
            Some(Value::String(kind)) => {
                let mut error = self.refuse(
                    &["grants", name, "kind"],
                    false,
                    format!("`{kind}` is not a grant kind."),
                    "Choose one of the grant kinds this host installs.",
                );
                error.fact(FactValue::Alternatives {
                    namespace: "grant kind".into(),
                    owner: Some(name.to_owned()),
                    names: KINDS.iter().map(|s| (*s).to_owned()).collect(),
                });
                return Err(error);
            }
            Some(_) => return Err(self.wrong(&["grants", name, "kind"], "a String")),
            None => {
                return Err(self.refuse(
                    &path,
                    false,
                    format!("Grant `{name}` has no `kind`."),
                    "Add the grant's kind, such as `kind = \"file-read\"`.",
                ));
            }
        };
        if grant.contains_key("delegation") {
            return Err(self.refuse(
                &["grants", name, "delegation"],
                true,
                "`delegation` has no values under `local-v1`.".into(),
                "Remove it: under `local-v1` a grant reaches worker tasks with every restriction, total and revocation kept, so there is no weaker delegation to choose.",
            ));
        }
        let _ = profile;
        match kind.as_str() {
            "file-read" | "file-write" => {
                let write = kind == "file-write";
                let allowed: &[&str] = if write {
                    &[
                        "kind",
                        "root",
                        "actions",
                        "recursive",
                        "persistence",
                        "limits",
                    ]
                } else {
                    &["kind", "root", "actions", "recursive", "limits"]
                };
                self.known(grant, &path, allowed)?;
                let root = self.required_text(grant, &path, "root")?;
                if root.contains('\0') {
                    return Err(
                        self.wrong(&["grants", name, "root"], "a path without NUL characters")
                    );
                }
                let actions = if write {
                    self.actions(grant, name, &["create", "replace", "rename", "remove"])?
                } else {
                    self.actions(grant, name, &["read", "inspect", "list"])?
                };
                let recursive = match grant.get("recursive") {
                    None => None,
                    Some(Value::Boolean(b)) => Some(*b),
                    Some(_) => return Err(self.wrong(&["grants", name, "recursive"], "a Boolean")),
                };
                let persistence = match self.text(grant, &path, "persistence")?.as_deref() {
                    None => None,
                    Some("accepted") => Some(Persistence::Accepted),
                    Some("written") => Some(Persistence::Written),
                    Some("durable") => Some(Persistence::Durable),
                    Some(other) => {
                        return Err(self.refuse(
                            &["grants", name, "persistence"],
                            false,
                            format!("`{other}` is not a persistence mode."),
                            "Choose accepted, written or durable.",
                        ));
                    }
                };
                let limits = if write {
                    self.limits(grant, name, &["maximum_write_bytes", "maximum_entries"])?
                } else {
                    self.limits(
                        grant,
                        name,
                        &[
                            "maximum_read_bytes",
                            "maximum_buffered_read_bytes",
                            "maximum_stream_bytes",
                            "maximum_entries",
                        ],
                    )?
                };
                let lpath = ["grants", name, "limits"];
                let total = |field| self.limit(&limits, &lpath, field, LimitRule::Total);
                let live = |field| self.limit(&limits, &lpath, field, LimitRule::Live);
                let file_limits = FileLimits {
                    read_total: total("maximum_read_bytes")?.and_then(LimitValue::finite),
                    write_total: total("maximum_write_bytes")?.and_then(LimitValue::finite),
                    buffered: live("maximum_buffered_read_bytes")?.and_then(LimitValue::finite),
                    stream: live("maximum_stream_bytes")?.and_then(LimitValue::finite),
                    entries: live("maximum_entries")?.and_then(LimitValue::finite),
                };
                Ok(Body::File {
                    write,
                    root,
                    actions,
                    recursive,
                    persistence,
                    limits: file_limits,
                })
            }
            "console" => {
                self.known(grant, &path, &["kind", "actions", "limits"])?;
                let listed = self.listed(grant, name, &["read", "write"], &[])?;
                let actions = ConsoleActions {
                    read: listed.contains(&"read"),
                    write: listed.contains(&"write"),
                };
                let limits = self.limits(grant, name, &["maximum_write_bytes"])?;
                Ok(Body::Console {
                    actions,
                    write_total: self
                        .limit(
                            &limits,
                            &["grants", name, "limits"],
                            "maximum_write_bytes",
                            LimitRule::Total,
                        )?
                        .and_then(LimitValue::finite),
                })
            }
            "state" => {
                self.known(grant, &path, &["kind", "limits"])?;
                let limits = self.limits(grant, name, &["maximum_cells"])?;
                Ok(Body::State {
                    cells: self
                        .limit(
                            &limits,
                            &["grants", name, "limits"],
                            "maximum_cells",
                            LimitRule::Live,
                        )?
                        .and_then(LimitValue::finite),
                })
            }
            "task" => {
                self.known(grant, &path, &["kind", "limits"])?;
                let limits = self.limits(grant, name, &["maximum_tasks"])?;
                Ok(Body::Task {
                    tasks: self
                        .limit(
                            &limits,
                            &["grants", name, "limits"],
                            "maximum_tasks",
                            LimitRule::Live,
                        )?
                        .and_then(LimitValue::finite),
                })
            }
            "clock" => {
                self.known(grant, &path, &["kind"])?;
                Ok(Body::Clock)
            }
            "environment" => {
                self.known(grant, &path, &["kind", "names", "limits"])?;
                let names = self.texts(grant, &path, "names")?.ok_or_else(|| {
                    self.refuse(
                        &path,
                        false,
                        format!("Grant `{name}` lists no `names`."),
                        "List the environment variables the program may read.",
                    )
                })?;
                let limits = self.limits(grant, name, &["maximum_snapshot_bytes"])?;
                Ok(Body::Environment {
                    names,
                    snapshot: self
                        .limit(
                            &limits,
                            &["grants", name, "limits"],
                            "maximum_snapshot_bytes",
                            LimitRule::Live,
                        )?
                        .and_then(LimitValue::finite),
                })
            }
            "application_urls" => {
                self.known(grant, &path, &["kind", "root", "limits"])?;
                let root = self.required_text(grant, &path, "root")?;
                let limits = self.limits(grant, name, &["maximum_url_bytes"])?;
                let url_bytes = self
                    .limit(
                        &limits,
                        &["grants", name, "limits"],
                        "maximum_url_bytes",
                        LimitRule::Live,
                    )?
                    .and_then(LimitValue::finite);
                if url_bytes.is_some_and(|n| n > 4096) {
                    return Err(self.refuse(
                        &["grants", name, "limits", "maximum_url_bytes"],
                        false,
                        "`maximum_url_bytes` is above 4,096.".into(),
                        "Application URLs are at most 4,096 bytes.",
                    ));
                }
                Ok(Body::ApplicationUrls { root, url_bytes })
            }
            "http-client" => self.http_client(name, grant),
            "http-server" => self.http_server(name, grant),
            "database" => self.database(name, grant),
            existing => self.existing(name, existing, grant),
        }
    }

    fn http_server(&mut self, name: &str, grant: &Table) -> Result<Body, HostError> {
        use crate::http_policy::{AddressClass, Cidr};
        use crate::http_server_policy::*;
        let path = ["grants", name];
        let mut known = vec!["kind", "listen", "peers", "tls", "compress"];
        known.extend(ServerLimits::FIELD_NAMES);
        self.known(grant, &path, &known)?;
        let listen = self
            .texts(grant, &path, "listen")?
            .ok_or_else(|| {
                self.wrong(
                    &["grants", name, "listen"],
                    "a nonempty list of literal IP:port addresses",
                )
            })?
            .iter()
            .map(|text| {
                text.parse::<std::net::SocketAddr>().map_err(|_| {
                    self.wrong(
                        &["grants", name, "listen"],
                        "literal IPv4:port or [IPv6]:port addresses",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let texts = self.texts(grant, &path, "peers")?.ok_or_else(|| {
            self.wrong(
                &["grants", name, "peers"],
                "a nonempty list of address classes or CIDRs",
            )
        })?;
        let mut peers = PeerScope {
            classes: vec![],
            cidrs: vec![],
        };
        for text in texts {
            if let Some(class) = AddressClass::parse(&text) {
                peers.classes.push(class);
            } else if let Some(range) = Cidr::parse(&text) {
                peers.cidrs.push(range);
            } else {
                return Err(self.wrong(
                    &["grants", name, "peers"],
                    "address classes (public, private, loopback, link-local, shared) or CIDRs",
                ));
            }
        }
        let mut limits = ServerLimits::default();
        for field in ServerLimits::FIELD_NAMES {
            if let Some(value) = grant.get(*field) {
                let value = value
                    .as_integer()
                    .and_then(|n| u64::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| self.wrong(&["grants", name, field], "a positive integer"))?;
                limits.set(field, value).map_err(|_| {
                    self.wrong(&["grants", name, field], "a positive representable limit")
                })?;
            }
        }
        let tls = match grant.get("tls") {
            None => None,
            Some(Value::Table(tls)) => {
                let path = ["grants", name, "tls"];
                self.known(tls, &path, &["certificate", "key"])?;
                let certificate = self.required_text(tls, &path, "certificate")?;
                let key = self.required_text(tls, &path, "key")?;
                if certificate.contains('\0') || key.contains('\0') {
                    return Err(self.wrong(&path, "file paths without NUL characters"));
                }
                Some(TlsFiles {
                    certificate: certificate.into(),
                    key: key.into(),
                })
            }
            Some(_) => {
                return Err(self.wrong(
                    &["grants", name, "tls"],
                    "a table with certificate and key paths",
                ));
            }
        };
        let compress = match grant.get("compress") {
            None => true,
            Some(Value::Boolean(value)) => *value,
            Some(_) => return Err(self.wrong(&["grants", name, "compress"], "a Boolean")),
        };
        let policy = HttpServerPolicy {
            listen,
            peers: vec![peers],
            tls,
            limits,
            compress,
        };
        policy.validate().map_err(|field| {
            self.wrong(
                &["grants", name, field],
                "a nonempty scope or positive representable limit",
            )
        })?;
        Ok(Body::HttpServer(
            Box::new(policy),
            ServerLimits::FIELD_NAMES
                .iter()
                .copied()
                .filter(|field| grant.contains_key(*field))
                .collect(),
        ))
    }

    /// A `database` grant: a driver, a folder, the names a program may open there, the rights
    /// it holds, and optional limits. Every field but `limits` must be given.
    fn database(&mut self, name: &str, grant: &Table) -> Result<Body, HostError> {
        use crate::database_policy::*;
        let path = ["grants", name];
        self.known(
            grant,
            &path,
            &["kind", "driver", "root", "databases", "actions", "limits"],
        )?;
        let driver_text = self.required_text(grant, &path, "driver")?;
        let driver = Driver::parse(&driver_text)
            .ok_or_else(|| self.wrong(&["grants", name, "driver"], "\"sqlite-v1\""))?;
        let root = self.required_text(grant, &path, "root")?;
        if root.contains('\0') {
            return Err(self.wrong(&["grants", name, "root"], "a path without NUL characters"));
        }
        let databases = match grant.get("databases") {
            None => {
                return Err(self.refuse(
                    &path,
                    false,
                    format!("Grant `{name}` gives no `databases`."),
                    "List the database files the program may open, or write `databases = \"any\"`.",
                ));
            }
            Some(Value::String(any)) if any == "any" => Databases::Any,
            Some(_) => {
                let names = self.texts(grant, &path, "databases")?.unwrap_or_default();
                for (index, listed) in names.iter().enumerate() {
                    if !valid_name(listed) {
                        return Err(self.wrong(
                            &["grants", name, "databases", &index.to_string()],
                            "a file name directly in the root, not ending in -journal, -wal or -shm",
                        ));
                    }
                }
                Databases::Listed(names)
            }
        };
        let listed = self.listed(grant, name, &["read", "write", "create", "migrate"], &[])?;
        let actions = DatabaseActions {
            read: listed.contains(&"read"),
            write: listed.contains(&"write"),
            create: listed.contains(&"create"),
            migrate: listed.contains(&"migrate"),
        };
        let fields = [
            "maximum_live_leases",
            "maximum_waiters",
            "maximum_native_bytes",
            "pool_reuse",
            "maximum_storage_bytes",
            "maximum_operations",
            "maximum_work",
            "maximum_rows",
            "maximum_result_bytes",
        ];
        let limits = self.limits(grant, name, &fields)?;
        let lpath = ["grants", name, "limits"];
        let total = |field| {
            self.limit(&limits, &lpath, field, LimitRule::Total)
                .map(|value| value.and_then(LimitValue::finite))
        };
        let live = |field| {
            self.limit(&limits, &lpath, field, LimitRule::Live)
                .map(|value| value.and_then(LimitValue::finite))
        };
        let within = |field: &str, value: Option<u64>, maximum: u64| {
            if value.is_some_and(|value| value > maximum) {
                Err(self.refuse(
                    &["grants", name, "limits", field],
                    false,
                    format!("`{field}` is above {maximum}."),
                    "Use a value within the profile's range.",
                ))
            } else {
                Ok(value)
            }
        };
        let live_leases = within(
            "maximum_live_leases",
            live("maximum_live_leases")?,
            MAXIMUM_LIVE_LEASES,
        )?;
        // Zero waiters is allowed: a request that finds no idle connection then fails at once.
        let waiters = within(
            "maximum_waiters",
            total("maximum_waiters")?,
            MAXIMUM_WAITERS,
        )?;
        let native_bytes = within(
            "maximum_native_bytes",
            live("maximum_native_bytes")?,
            PROFILE_NATIVE_BYTES,
        )?;
        let pool_reuse = match limits.get("pool_reuse") {
            None => None,
            Some(Value::Boolean(reuse)) => Some(*reuse),
            Some(_) => {
                return Err(self.wrong(&["grants", name, "limits", "pool_reuse"], "a Boolean"));
            }
        };
        Ok(Body::Database(Box::new(DatabasePolicy {
            driver,
            root: std::path::PathBuf::from(root),
            databases,
            actions,
            limits: DatabaseLimits {
                live_leases,
                waiters,
                native_bytes,
                pool_reuse,
                storage_total: total("maximum_storage_bytes")?,
                operations_total: total("maximum_operations")?,
                work_total: total("maximum_work")?,
                rows: live("maximum_rows")?,
                result_bytes: live("maximum_result_bytes")?,
            },
        })))
    }

    /// An `http-client` grant. A field that must be given is refused when omitted; `ports` may
    /// be omitted for listed origins and must be given with `"any"`; at least one of
    /// `address_classes` and `address_cidrs` is given.
    fn http_transport(
        &mut self,
        name: &str,
        grant: &Table,
    ) -> Result<crate::http_policy::HttpTransport, HostError> {
        use crate::http_policy::*;
        let mut out = HttpTransport::default();
        let path = ["grants", name, "transport"];
        let Some(value) = grant.get("transport") else {
            return Ok(out);
        };
        let table = value
            .as_table()
            .ok_or_else(|| self.wrong(&path, "a table"))?;
        self.known(
            table,
            &path,
            &[
                "decompress",
                "maximum_encoded_response_bytes",
                "maximum_connections",
                "maximum_pool_origins",
                "maximum_idle_connections",
                "idle_seconds",
                "proxy",
            ],
        )?;
        if let Some(value) = table.get("decompress") {
            out.decompress = value
                .as_bool()
                .ok_or_else(|| self.wrong(&path, "a Boolean decompress value"))?;
        }
        for (field, target) in [
            (
                "maximum_encoded_response_bytes",
                &mut out.encoded_response_bytes,
            ),
            ("idle_seconds", &mut out.idle_seconds),
        ] {
            if let Some(value) = table.get(field) {
                *target = value
                    .as_integer()
                    .and_then(|n| u64::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| self.wrong(&path, "positive transport limits"))?;
            }
        }
        for (field, target) in [
            ("maximum_connections", &mut out.connections),
            ("maximum_pool_origins", &mut out.pool_origins),
            ("maximum_idle_connections", &mut out.idle_connections),
        ] {
            if let Some(value) = table.get(field) {
                *target = value
                    .as_integer()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| self.wrong(&path, "representable transport limits"))?;
            }
        }
        if !table.contains_key("maximum_pool_origins") {
            out.pool_origins = out.pool_origins.min(out.connections);
        }
        if !table.contains_key("maximum_idle_connections") {
            out.idle_connections = out.idle_connections.min(out.connections);
        }
        if let Some(value) = table.get("proxy") {
            let proxy = value
                .as_table()
                .ok_or_else(|| self.wrong(&path, "a proxy table"))?;
            let path = ["grants", name, "transport", "proxy"];
            self.known(
                proxy,
                &path,
                &[
                    "origin",
                    "address_classes",
                    "address_cidrs",
                    "credential_env",
                ],
            )?;
            let origin = Origin::parse(&self.required_text(proxy, &path, "origin")?)
                .map_err(|expected| self.wrong(&path, expected))?;
            let address_classes = self
                .texts(proxy, &path, "address_classes")?
                .unwrap_or_default()
                .iter()
                .map(|text| {
                    AddressClass::parse(text)
                        .ok_or_else(|| self.wrong(&path, "known proxy address classes"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let address_cidrs = self
                .texts(proxy, &path, "address_cidrs")?
                .unwrap_or_default()
                .iter()
                .map(|text| Cidr::parse(text).ok_or_else(|| self.wrong(&path, "valid proxy CIDRs")))
                .collect::<Result<Vec<_>, _>>()?;
            let credential_env = self.text(proxy, &path, "credential_env")?;
            if credential_env.as_ref().is_some_and(|v| {
                v.is_empty()
                    || !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    || v.as_bytes()[0].is_ascii_digit()
            }) {
                return Err(self.wrong(&path, "a valid credential environment variable"));
            }
            out.proxy = Some(HttpProxy {
                origin,
                address_classes,
                address_cidrs,
                credential_env,
            });
        }
        if !out.valid() {
            return Err(self.wrong(
                &path,
                "positive bounded transport limits and an explicit HTTP proxy address scope",
            ));
        }
        Ok(out)
    }

    fn http_client(&mut self, name: &str, grant: &Table) -> Result<Body, HostError> {
        use crate::http_policy::*;
        let path = ["grants", name];
        self.known(
            grant,
            &path,
            &[
                "kind",
                "origins",
                "schemes",
                "ports",
                "methods",
                "actions",
                "paths",
                "address_classes",
                "address_cidrs",
                "tls_trust",
                "credentials",
                "limits",
                "transport",
            ],
        )?;
        let missing = |reader: &Self, field: &str, remedy: &str| {
            reader.refuse(
                &["grants", name],
                false,
                format!("Grant `{name}` gives no `{field}`."),
                remedy,
            )
        };
        let origins = match grant.get("origins") {
            None => {
                return Err(missing(
                    self,
                    "origins",
                    "List the origins the program may reach, or write `origins = \"any\"`.",
                ));
            }
            Some(Value::String(any)) if any == "any" => Origins::Any,
            Some(_) => {
                let texts = self.texts(grant, &path, "origins")?.unwrap_or_default();
                let mut origins = Vec::new();
                for (index, text) in texts.iter().enumerate() {
                    let index = index.to_string();
                    let origin = Origin::parse(text).map_err(|expected| {
                        self.wrong(&["grants", name, "origins", &index], expected)
                    })?;
                    origins.push(origin);
                }
                Origins::Listed(origins)
            }
        };
        let schemes = self
            .texts(grant, &path, "schemes")?
            .ok_or_else(|| {
                missing(
                    self,
                    "schemes",
                    "List `https`, and `http` only if plain HTTP is allowed.",
                )
            })?
            .iter()
            .enumerate()
            .map(|(index, text)| {
                Scheme::parse(text).ok_or_else(|| {
                    self.wrong(
                        &["grants", name, "schemes", &index.to_string()],
                        "https or http",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let ports = match grant.get("ports") {
            None if origins == Origins::Any => {
                return Err(missing(
                    self,
                    "ports",
                    "With `origins = \"any\"`, list the ports the program may reach.",
                ));
            }
            None => None,
            Some(Value::Array(items)) => Some(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| match item {
                        Value::Integer(port) if (1..=65535).contains(port) => Ok(*port as u16),
                        _ => Err(self.wrong(
                            &["grants", name, "ports", &index.to_string()],
                            "a port from 1 to 65535",
                        )),
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Some(_) => return Err(self.wrong(&["grants", name, "ports"], "a list of ports")),
        };
        if let Origins::Listed(listed) = &origins {
            for origin in listed {
                if !schemes.contains(&origin.scheme) {
                    return Err(self.refuse(
                        &["grants", name, "origins"],
                        false,
                        format!(
                            "`{}` uses a scheme this grant does not list.",
                            origin.text()
                        ),
                        "Add its scheme to `schemes`, or remove the origin.",
                    ));
                }
                if ports
                    .as_ref()
                    .is_some_and(|ports| !ports.contains(&origin.port))
                {
                    return Err(self.refuse(
                        &["grants", name, "origins"],
                        false,
                        format!("`{}` uses a port this grant does not list.", origin.text()),
                        "Add its port to `ports`, or remove the origin.",
                    ));
                }
            }
        }
        let methods = self
            .texts(grant, &path, "methods")?
            .ok_or_else(|| {
                missing(
                    self,
                    "methods",
                    "List the methods the program may send, such as GET and HEAD.",
                )
            })?
            .iter()
            .enumerate()
            .map(|(index, text)| {
                Method::parse(text).ok_or_else(|| {
                    self.wrong(
                        &["grants", name, "methods", &index.to_string()],
                        "one of GET, HEAD, POST, PUT, PATCH, DELETE and OPTIONS",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let listed = self.listed(grant, name, &["request", "send-body", "receive-body"], &[])?;
        let actions = HttpActions {
            request: listed.contains(&"request"),
            send_body: listed.contains(&"send-body"),
            receive_body: listed.contains(&"receive-body"),
        };
        let paths = self.texts(grant, &path, "paths")?;
        let address_classes = self
            .texts(grant, &path, "address_classes")?
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(index, text)| {
                AddressClass::parse(text).ok_or_else(|| {
                    self.wrong(
                        &["grants", name, "address_classes", &index.to_string()],
                        "one of public, private, loopback, link-local and shared",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let address_cidrs = self
            .texts(grant, &path, "address_cidrs")?
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(index, text)| {
                Cidr::parse(text).ok_or_else(|| {
                    self.wrong(
                        &["grants", name, "address_cidrs", &index.to_string()],
                        "an IPv4 or IPv6 range such as 192.168.1.0/24",
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if address_classes.is_empty() && address_cidrs.is_empty() {
            return Err(missing(
                self,
                "address_classes",
                "List the address classes (public, private, loopback, link-local, shared) or the address ranges the program may reach.",
            ));
        }
        let tls_trust = match grant.get("tls_trust") {
            None => TlsTrust::Public,
            Some(Value::String(public)) if public == "public" => TlsTrust::Public,
            Some(Value::Table(table)) => {
                let certificates =
                    self.required_text(table, &["grants", name, "tls_trust"], "certificates")?;
                let path = std::path::PathBuf::from(&certificates);
                let path = match (&self.input.base, path.is_absolute()) {
                    (_, true) => path,
                    (Some(base), false) => base.join(path),
                    (None, false) => {
                        return Err(self.refuse(
                            &["grants", name, "tls_trust", "certificates"],
                            false,
                            "A relative certificate file needs the policy's folder.".into(),
                            "Give an absolute path when the policy is read from a descriptor.",
                        ));
                    }
                };
                TlsTrust::Certificates(path)
            }
            Some(_) => {
                return Err(self.wrong(
                    &["grants", name, "tls_trust"],
                    "\"public\" or a table with `certificates`",
                ));
            }
        };
        let credentials = match grant.get("credentials") {
            None => Vec::new(),
            Some(Value::Array(items)) => {
                let mut credentials = Vec::new();
                for (index, item) in items.iter().enumerate() {
                    let index = index.to_string();
                    let at = ["grants", name, "credentials", index.as_str()];
                    let Value::Table(table) = item else {
                        return Err(self.wrong(&at, "a table"));
                    };
                    self.known(
                        table,
                        &at,
                        &[
                            "origin",
                            "methods",
                            "paths",
                            "header",
                            "prefix",
                            "credential_env",
                        ],
                    )?;
                    let origin = self.required_text(table, &at, "origin")?;
                    let origin =
                        Origin::parse(&origin).map_err(|expected| self.wrong(&at, expected))?;
                    if origin.scheme == Scheme::Http {
                        return Err(self.refuse(
                            &at,
                            false,
                            format!(
                                "The credential for `{}` would travel in plain text.",
                                origin.text()
                            ),
                            "Bind credentials to https origins only.",
                        ));
                    }
                    let allowed = match &origins {
                        Origins::Any => {
                            schemes.contains(&origin.scheme)
                                && ports
                                    .as_ref()
                                    .is_none_or(|ports| ports.contains(&origin.port))
                        }
                        Origins::Listed(listed) => listed.contains(&origin),
                    };
                    if !allowed {
                        return Err(self.refuse(
                            &at,
                            false,
                            format!(
                                "The credential's origin `{}` is not allowed by this grant.",
                                origin.text()
                            ),
                            "Bind the credential to an origin the grant allows.",
                        ));
                    }
                    let methods = match self.texts(table, &at, "methods")? {
                        None => None,
                        Some(texts) => Some(
                            texts
                                .iter()
                                .map(|text| {
                                    Method::parse(text)
                                        .filter(|method| methods.contains(method))
                                        .ok_or_else(|| self.wrong(&at, "methods this grant allows"))
                                })
                                .collect::<Result<Vec<_>, _>>()?,
                        ),
                    };
                    let paths = self.texts(table, &at, "paths")?;
                    let header = self
                        .required_text(table, &at, "header")?
                        .to_ascii_lowercase();
                    let prefix = self.text(table, &at, "prefix")?.unwrap_or_default();
                    let credential_env = self.required_text(table, &at, "credential_env")?;
                    credentials.push(Credential {
                        origin,
                        methods,
                        paths,
                        header,
                        prefix,
                        credential_env,
                    });
                }
                credentials
            }
            Some(_) => return Err(self.wrong(&["grants", name, "credentials"], "a list of tables")),
        };
        let limits = self.limits(
            grant,
            name,
            &[
                "maximum_upload_bytes",
                "maximum_download_bytes",
                "maximum_buffered_response_bytes",
                "maximum_active_requests",
                "maximum_pending_requests",
            ],
        )?;
        let lpath = ["grants", name, "limits"];
        let total = |reader: &Self, field| reader.limit(&limits, &lpath, field, LimitRule::Total);
        let live = |reader: &Self, field| reader.limit(&limits, &lpath, field, LimitRule::Live);
        let limits = HttpLimits {
            upload_total: total(self, "maximum_upload_bytes")?.and_then(LimitValue::finite),
            download_total: total(self, "maximum_download_bytes")?.and_then(LimitValue::finite),
            buffered_response: live(self, "maximum_buffered_response_bytes")?
                .and_then(LimitValue::finite),
            active: live(self, "maximum_active_requests")?.and_then(LimitValue::finite),
            pending: live(self, "maximum_pending_requests")?.and_then(LimitValue::finite),
        };
        let transport = self.http_transport(name, grant)?;
        Ok(Body::HttpClient(Box::new(HttpPolicy {
            origins,
            schemes,
            ports,
            methods,
            actions,
            paths,
            address_classes,
            address_cidrs,
            tls_trust,
            credentials,
            limits,
            transport,
        })))
    }

    /// Entropy, secret, secret-export and provider grants: check the schema 2 fields, then
    /// translate them to the existing manifest form.
    fn existing(&mut self, name: &str, kind: &str, grant: &Table) -> Result<Body, HostError> {
        let path = ["grants", name];
        // (top-level fields, limits: (schema 2 name, existing name, rule))
        let (fields, limits, host_kind): (&[&str], &[ExistingLimit], Kind) = match kind {
            "entropy" => (
                &["kind", "limits"],
                &[
                    ("maximum_entropy_bytes", "maximum_bytes", LimitRule::Metered),
                    ("maximum_calls", "maximum_calls", LimitRule::Metered),
                ],
                Kind::Entropy,
            ),
            "secret-export" => (
                &["kind", "from", "purposes", "limits"],
                &[
                    ("maximum_export_bytes", "maximum_bytes", LimitRule::Metered),
                    ("maximum_calls", "maximum_calls", LimitRule::Metered),
                ],
                Kind::SecretExport,
            ),
            "secret" => (
                &["kind", "slots", "create", "limits"],
                &[
                    (
                        "maximum_live_handles",
                        "maximum_live_handles",
                        LimitRule::Live,
                    ),
                    ("maximum_live_bytes", "maximum_live_bytes", LimitRule::Live),
                    ("maximum_in_flight", "maximum_in_flight", LimitRule::Live),
                    (
                        "maximum_operations",
                        "maximum_operations",
                        LimitRule::Metered,
                    ),
                    (
                        "maximum_password_operations",
                        "maximum_password_operations",
                        LimitRule::Metered,
                    ),
                ],
                Kind::Secret,
            ),
            _ => (
                &[
                    "kind",
                    "operations",
                    "endpoints",
                    "credential_env",
                    "limits",
                ],
                &[
                    ("maximum_message_bytes", "maximum_bytes", LimitRule::Live),
                    (
                        "timeout_nanoseconds",
                        "timeout_nanoseconds",
                        LimitRule::Live,
                    ),
                    // Counted by the host; the existing provider form has no call total.
                    ("maximum_calls", "", LimitRule::Metered),
                ],
                Kind::ProviderGrant,
            ),
        };
        self.known(grant, &path, fields)?;
        let names: Vec<&str> = limits.iter().map(|(n, _, _)| *n).collect();
        let table = self.limits(grant, name, &names)?;
        let mut translated = Table::new();
        for (key, value) in grant {
            if key != "limits" {
                translated.insert(key.clone(), value.clone());
            }
        }
        if kind == "secret" && !translated.contains_key("create") {
            translated.insert("create".into(), Value::Array(Vec::new()));
        }
        let mut shown = Vec::new();
        for (field, existing, rule) in limits {
            let value = self
                .limit(&table, &["grants", name, "limits"], field, *rule)?
                .ok_or_else(|| {
                    let remedy = if *rule == LimitRule::Metered {
                        "Set this counter, finite or \"unlimited\"; metered work always states its total."
                    } else {
                        "Set this bound; it has no profile default."
                    };
                    self.refuse(
                        &path,
                        false,
                        format!("Grant `{name}` needs `limits.{field}`."),
                        remedy,
                    )
                })?;
            let stored = match value {
                LimitValue::AtMost(n) => i64::try_from(n).unwrap_or(UNLIMITED_COUNTER),
                LimitValue::Unlimited => UNLIMITED_COUNTER,
                LimitValue::NoTotal => unreachable!("only finite or unlimited values are read"),
            };
            if !existing.is_empty() {
                translated.insert((*existing).to_owned(), Value::Integer(stored));
            }
            shown.push((*field, value));
        }
        Ok(Body::Existing {
            kind: host_kind,
            table: translated,
            limits: shown,
        })
    }
}

/// A counter of an existing kind: its schema 2 name, its existing name, and its rule.
type ExistingLimit = (&'static str, &'static str, LimitRule);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LimitRule {
    /// A live or structural bound: at least 1, never unlimited.
    Live,
    /// A cumulative total of local IO: any nonnegative integer; omitted means no total.
    Total,
    /// A metered counter: finite or "unlimited", and always stated.
    Metered,
}

fn depth(value: &Value) -> usize {
    match value {
        Value::Table(t) => 1 + t.values().map(depth).max().unwrap_or(0),
        Value::Array(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}
