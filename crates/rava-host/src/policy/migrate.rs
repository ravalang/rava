//! `rava migrate`: the launch policy equivalent to a manifest's legacy `[grants]` selections.
//! Every value is written out, so a later profile cannot change what the policy means, and
//! the result is evaluated again and refused if it would grant anything the selections did not.
//! The one exception is a console total: schema 2 counts written bytes only, so standard input
//! is no longer counted, and the policy says so.
use super::{DocumentInput, Inputs, evaluate};
use crate::{
    HostError, Kind, LaunchSelections, Persistence, Request, console::ConsoleActions, files::Scope,
    launch_selections,
};
use std::path::{Path, PathBuf};
use toml::{Table, Value};

/// A converted policy and the changes in meaning a reader should know about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Migration {
    /// The schema 2 policy, as TOML with the changes as leading comments.
    pub policy: String,
    pub changes: Vec<String>,
}

/// The largest TOML integer, which the legacy forms and schema 2 use for `"unlimited"`.
const UNLIMITED: i64 = i64::MAX;

/// Converts the legacy selections `mappings` (`LABEL=NAME`) of `manifest`, whose relative roots
/// resolve against `base`, for an entry with `parameters` as `(label, source type)`.
pub fn migrate(
    manifest: &str,
    base: &Path,
    mappings: &[String],
    parameters: &[(String, String)],
    working_directory: &Path,
) -> Result<Migration, HostError> {
    let legacy = launch_selections(manifest, base, mappings, parameters)?;
    let doc: Table = manifest
        .parse()
        .map_err(|_| HostError::internal("migrate grants", "The manifest stopped parsing."))?;
    let tables = doc
        .get("grants")
        .and_then(Value::as_table)
        .cloned()
        .unwrap_or_default();
    let mut changes = Vec::new();
    let mut bindings = Table::new();
    let mut grants = Table::new();
    for ((label, _), request) in parameters.iter().zip(&legacy.requests) {
        bindings.insert(label.clone(), Value::String(request.name.clone()));
        if grants.contains_key(&request.name) {
            continue;
        }
        let raw = tables
            .get(&request.name)
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default();
        let grant = convert(request, &raw, &legacy, &mut changes)?;
        grants.insert(request.name.clone(), Value::Table(grant));
    }
    if legacy
        .requests
        .iter()
        .any(|r| matches!(r.kind, Kind::FileRead | Kind::FileWrite))
    {
        changes.insert(
            0,
            "Roots are absolute paths: the manifest's resolve against its folder, a policy's against the policy's folder.".into(),
        );
    }
    let mut document = Table::new();
    document.insert("schema".into(), Value::Integer(2));
    document.insert("profile".into(), Value::String("local-v1".into()));
    document.insert("bindings".into(), Value::Table(bindings));
    document.insert("grants".into(), Value::Table(grants));
    let body = toml::to_string(&document)
        .map_err(|error| HostError::internal("write the launch policy", error.to_string()))?;
    let mut policy = String::from(
        "# Converted from legacy [grants] selections by `rava migrate`.\n# Every limit is written out, so a later profile cannot change this policy's meaning.\n",
    );
    for change in &changes {
        policy.push_str("# Changed meaning: ");
        policy.push_str(change);
        policy.push('\n');
    }
    policy.push('\n');
    policy.push_str(&body);
    check(&policy, &legacy, parameters, working_directory)?;
    Ok(Migration { policy, changes })
}

/// One legacy grant as a schema 2 grant table.
fn convert(
    request: &Request,
    raw: &Table,
    legacy: &LaunchSelections,
    changes: &mut Vec<String>,
) -> Result<Table, HostError> {
    let mut grant = Table::new();
    let mut limits = Table::new();
    let integer = |n: usize| Value::Integer(i64::try_from(n).unwrap_or(UNLIMITED));
    let kind = match request.kind {
        Kind::FileRead | Kind::FileWrite => {
            let write = request.kind == Kind::FileWrite;
            let root = request.root.as_deref().unwrap_or(Path::new("."));
            let root = std::fs::canonicalize(root)
                .map_err(|error| HostError::io("resolve the grant root", Some(root), &error))?;
            grant.insert("root".into(), Value::String(text(&root, &request.name)?));
            let policy = request.file_policy.unwrap_or_default();
            grant.insert(
                "actions".into(),
                Value::Array(
                    kind_actions(request.kind, policy.actions)
                        .names()
                        .into_iter()
                        .map(|a| Value::String(a.into()))
                        .collect(),
                ),
            );
            grant.insert(
                "recursive".into(),
                Value::Boolean(policy.scope == Scope::Tree),
            );
            if write {
                let persistence = match request.persistence {
                    Persistence::Written => "written",
                    Persistence::Accepted => "accepted",
                    Persistence::Durable => "durable",
                };
                grant.insert("persistence".into(), Value::String(persistence.into()));
                limits.insert("maximum_write_bytes".into(), integer(request.maximum));
            } else {
                limits.insert(
                    "maximum_buffered_read_bytes".into(),
                    integer(request.maximum),
                );
                // A legacy read bound applies to each opened stream as well.
                limits.insert("maximum_stream_bytes".into(), integer(request.maximum));
            }
            limits.insert("maximum_entries".into(), integer(policy.maximum_entries));
            if write { "file-write" } else { "file-read" }
        }
        Kind::Console => {
            grant.insert(
                "actions".into(),
                Value::Array(vec![
                    Value::String("read".into()),
                    Value::String("write".into()),
                ]),
            );
            limits.insert("maximum_write_bytes".into(), integer(request.maximum));
            if i64::try_from(request.maximum).is_ok_and(|n| n < UNLIMITED) {
                changes.push(format!(
                    "Grant `{}` no longer counts standard input against its total: `maximum_write_bytes` counts written bytes only.",
                    request.name
                ));
            }
            "console"
        }
        Kind::State => {
            limits.insert("maximum_cells".into(), integer(request.maximum));
            "state"
        }
        Kind::TaskAuthority => {
            limits.insert("maximum_tasks".into(), integer(request.maximum));
            "task"
        }
        Kind::Clock => "clock",
        // Legacy `[grants]` tables have no HTTP client kind, so none reaches migration.
        Kind::HttpClient | Kind::HttpServer | Kind::Database => {
            return Err(HostError::internal(
                "migrate grants",
                "A legacy grant cannot be an HTTP client or database grant.",
            ));
        }
        Kind::ApplicationUrls => {
            let root = request.root.as_deref().unwrap_or(Path::new("/"));
            grant.insert("root".into(), Value::String(text(root, &request.name)?));
            limits.insert("maximum_url_bytes".into(), integer(request.maximum));
            "application_urls"
        }
        Kind::Environment => {
            let selected = legacy.environments.get(&request.name).ok_or_else(|| {
                HostError::internal("migrate grants", "An environment grant has no names.")
            })?;
            grant.insert(
                "names".into(),
                Value::Array(selected.names.iter().cloned().map(Value::String).collect()),
            );
            limits.insert(
                "maximum_snapshot_bytes".into(),
                integer(selected.maximum_bytes),
            );
            "environment"
        }
        Kind::Entropy | Kind::Secret | Kind::SecretExport | Kind::ProviderGrant => {
            // (existing name, schema 2 name) for each counter; other fields keep their meaning.
            let (kind, renamed): (&str, &[(&str, &str)]) = match request.kind {
                Kind::Entropy => (
                    "entropy",
                    &[
                        ("maximum_bytes", "maximum_entropy_bytes"),
                        ("maximum_calls", "maximum_calls"),
                    ],
                ),
                Kind::SecretExport => (
                    "secret-export",
                    &[
                        ("maximum_bytes", "maximum_export_bytes"),
                        ("maximum_calls", "maximum_calls"),
                    ],
                ),
                Kind::Secret => (
                    "secret",
                    &[
                        ("maximum_live_handles", "maximum_live_handles"),
                        ("maximum_live_bytes", "maximum_live_bytes"),
                        ("maximum_in_flight", "maximum_in_flight"),
                        ("maximum_operations", "maximum_operations"),
                        ("maximum_password_operations", "maximum_password_operations"),
                    ],
                ),
                _ => (
                    "provider",
                    &[
                        ("maximum_bytes", "maximum_message_bytes"),
                        ("timeout_nanoseconds", "timeout_nanoseconds"),
                    ],
                ),
            };
            for (key, value) in raw {
                if key == "kind" {
                    continue;
                }
                match renamed.iter().find(|(existing, _)| existing == key) {
                    Some((_, name)) => {
                        let value = match value {
                            Value::Integer(UNLIMITED) => Value::String("unlimited".into()),
                            other => other.clone(),
                        };
                        limits.insert((*name).into(), value);
                    }
                    None => {
                        grant.insert(key.clone(), value.clone());
                    }
                }
            }
            if request.kind == Kind::ProviderGrant {
                limits.insert("maximum_calls".into(), Value::String("unlimited".into()));
                changes.push(format!(
                    "Grant `{}` states `maximum_calls = \"unlimited\"`: legacy provider grants had no call total. Set a number to cap its calls.",
                    request.name
                ));
            }
            kind
        }
    };
    let mut table = Table::new();
    table.insert("kind".into(), Value::String(kind.into()));
    table.extend(grant);
    if !limits.is_empty() {
        table.insert("limits".into(), Value::Table(limits));
    }
    Ok(table)
}

/// The actions a file grant of `kind` can use. A legacy file policy holds every action of both
/// kinds; read operations check only read actions and write operations only write actions.
fn kind_actions(kind: Kind, actions: crate::files::Actions) -> crate::files::Actions {
    use crate::files::Actions;
    actions.intersection(if kind == Kind::FileRead {
        Actions::ALL_READ
    } else {
        Actions::CREATE
            .union(Actions::REPLACE)
            .union(Actions::RENAME)
            .union(Actions::REMOVE)
    })
}

fn text(path: &Path, name: &str) -> Result<String, HostError> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        HostError::request(
            name,
            "root",
            "Name a root whose absolute path is UTF-8; launch policies hold UTF-8 text.",
        )
    })
}

/// Evaluates the converted policy and refuses it unless it grants exactly what the legacy
/// selections did. A difference is a defect in this converter, never a choice.
fn check(
    policy: &str,
    legacy: &LaunchSelections,
    parameters: &[(String, String)],
    working_directory: &Path,
) -> Result<(), HostError> {
    let converted = evaluate(
        &Inputs {
            document: Some(DocumentInput {
                name: "converted policy".into(),
                text: policy.to_owned(),
                base: None,
            }),
            flags: Vec::new(),
            working_directory: working_directory.to_path_buf(),
        },
        parameters,
    )?
    .selections;
    let same = legacy.requests.len() == converted.requests.len()
        && legacy
            .requests
            .iter()
            .zip(&converted.requests)
            .all(|(a, b)| effective(a, legacy) == effective(b, &converted))
        && legacy.environments == converted.environments
        && legacy.security == converted.security
        && converted.provider_calls.is_empty()
        && converted.lifetimes.is_empty();
    if same {
        Ok(())
    } else {
        Err(HostError::internal(
            "migrate grants",
            "The converted policy would not grant exactly what the legacy selections grant.",
        ))
    }
}

type Effective = (
    String,
    Kind,
    Option<PathBuf>,
    usize,
    Persistence,
    Option<rava_services::provider::ProviderRequest>,
    Option<(
        crate::files::Actions,
        Scope,
        usize,
        Option<u64>,
        Option<u64>,
    )>,
    Option<ConsoleActions>,
);

/// What a request grants, whichever form spelled it: a legacy read bound also bounds each
/// stream, which schema 2 spells `maximum_stream_bytes`, and a legacy console grant holds both
/// actions. A console total is compared as a write total, the one recorded change.
fn effective(request: &Request, selections: &LaunchSelections) -> Effective {
    let console = (request.kind == Kind::Console).then(|| {
        selections
            .console
            .get(&request.name)
            .copied()
            .unwrap_or(ConsoleActions::BOTH)
    });
    let policy = request.file_policy.map(|p| {
        let stream = if p.bounded_streams {
            Some(request.maximum as u64)
        } else {
            p.maximum_stream_bytes
        };
        let stream = if request.kind == Kind::FileRead {
            stream
        } else {
            None
        };
        (
            kind_actions(request.kind, p.actions),
            p.scope,
            p.maximum_entries,
            stream,
            p.read_total,
        )
    });
    let root = request
        .root
        .as_deref()
        .map(|root| std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()));
    (
        request.name.clone(),
        request.kind,
        root,
        request.maximum,
        request.persistence,
        request.provider.clone(),
        policy,
        console,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "rava-migrate-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(path.join("data")).unwrap();
            std::fs::create_dir_all(path.join("out")).unwrap();
            Self(std::fs::canonicalize(path).unwrap())
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const MANIFEST: &str = r#"
[grants.input]
kind = "file-read"
root = "data"
maximum_bytes = 4096
maximum_entries = 100

[grants.output]
kind = "file-write"
root = "out"
maximum_bytes = 8192
remove = true
persistence = "durable"

[grants.terminal]
kind = "console"
maximum_bytes = 64

[grants.cells]
kind = "state"
maximum_cells = 8

[grants.workers]
kind = "task"
maximum_tasks = 2

[grants.clock]
kind = "clock"

[grants.urls]
kind = "application_urls"
root = "/app/"
maximum_bytes = 256

[grants.settings]
kind = "environment"
names = ["APP_MODE"]
maximum_bytes = 64

[grants.random]
kind = "entropy"
maximum_bytes = 4096
maximum_calls = 9223372036854775807

[grants.service]
kind = "provider"
operations = ["send"]
endpoints = ["https://example.invalid"]
credential_env = "RAVA_SYNTHETIC_CONFIGURATION"
maximum_bytes = 1024
timeout_nanoseconds = 1000000000
"#;

    fn selections() -> (Vec<String>, Vec<(String, String)>) {
        let pairs = [
            ("input", "input", Kind::FileRead),
            ("output", "output", Kind::FileWrite),
            ("terminal", "terminal", Kind::Console),
            ("cells", "cells", Kind::State),
            ("workers", "workers", Kind::TaskAuthority),
            ("clock", "clock", Kind::Clock),
            ("urls", "urls", Kind::ApplicationUrls),
            ("settings", "settings", Kind::Environment),
            ("random", "random", Kind::Entropy),
            ("service", "service", Kind::ProviderGrant),
        ];
        (
            pairs.iter().map(|(l, n, _)| format!("{l}={n}")).collect(),
            pairs
                .iter()
                .map(|(l, _, k)| ((*l).to_owned(), k.source().to_owned()))
                .collect(),
        )
    }

    #[test]
    fn migrate_round_trips_every_legacy_kind() {
        let folder = Folder::new();
        let (mappings, parameters) = selections();
        let migration = migrate(MANIFEST, &folder.0, &mappings, &parameters, &folder.0).unwrap();
        let text = &migration.policy;
        assert!(text.starts_with("# Converted from legacy [grants] selections"));
        assert!(text.contains(&format!("root = {:?}", folder.0.join("data"))));
        assert!(text.contains("maximum_stream_bytes = 4096"));
        assert!(text.contains("persistence = \"durable\""));
        assert!(text.contains("\"remove\""));
        assert!(text.contains("maximum_calls = \"unlimited\""), "{text}");
        assert!(text.contains("actions = [\"read\", \"write\"]"), "{text}");
        assert_eq!(migration.changes.len(), 3, "{:?}", migration.changes);
        assert!(migration.changes[0].starts_with("Roots are absolute paths"));
        assert!(migration.changes[1].contains("`terminal` no longer counts standard input"));
        assert!(migration.changes[2].contains("`service`"));
        // An unlimited console total converts with no change in meaning.
        let unlimited = MANIFEST.replace(
            "kind = \"console\"\nmaximum_bytes = 64",
            "kind = \"console\"\nmaximum_bytes = 9223372036854775807",
        );
        let exact = migrate(&unlimited, &folder.0, &mappings, &parameters, &folder.0).unwrap();
        assert_eq!(exact.changes.len(), 2, "{:?}", exact.changes);
        // The policy stands on its own, from any folder.
        let elsewhere = Folder::new();
        let evaluated = evaluate(
            &Inputs {
                document: Some(DocumentInput {
                    name: "converted".into(),
                    text: text.clone(),
                    base: Some(elsewhere.0.clone()),
                }),
                flags: Vec::new(),
                working_directory: elsewhere.0.clone(),
            },
            &parameters,
        )
        .unwrap();
        assert_eq!(evaluated.plan.entries.len(), parameters.len());
    }

    #[test]
    fn migrate_refuses_a_widening() {
        let folder = Folder::new();
        let (mappings, parameters) = selections();
        let migration = migrate(MANIFEST, &folder.0, &mappings, &parameters, &folder.0).unwrap();
        let legacy = launch_selections(MANIFEST, &folder.0, &mappings, &parameters).unwrap();
        for (from, to) in [
            ("maximum_cells = 8", "maximum_cells = 9"),
            ("\"/app/\"", "\"/\""),
            ("maximum_stream_bytes = 4096\n", ""),
            ("maximum_write_bytes = 64", "maximum_write_bytes = 65"),
        ] {
            assert!(migration.policy.contains(from), "{from}");
            let widened = migration.policy.replace(from, to);
            assert!(
                check(&widened, &legacy, &parameters, &folder.0).is_err(),
                "{from} -> {to}"
            );
        }
        assert!(check(&migration.policy, &legacy, &parameters, &folder.0).is_ok());
    }

    #[test]
    fn migrate_checks_the_selections_like_a_launch() {
        let folder = Folder::new();
        let (mut mappings, parameters) = selections();
        mappings.pop();
        assert!(migrate(MANIFEST, &folder.0, &mappings, &parameters, &folder.0).is_err());
    }
}
