//! What a program's entry needs: the permission description `rava inspect` shows, `rava
//! build` embeds in the executable, and `rava launch` reads without running the program.
use crate::HostError;
use rava_source::diagnostic::{FactValue, Reason};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// The largest description an executable may carry.
pub const MAXIMUM_DESCRIPTION_BYTES: usize = 64 << 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    pub schema: u32,
    /// The language version the program was checked under.
    pub language: String,
    /// The entry function.
    pub entry: String,
    /// Whether the entry takes the program's own arguments.
    pub arguments: bool,
    pub grants: Vec<Requirement>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    pub label: String,
    /// The entry parameter's source type, such as `FileRead`.
    #[serde(rename = "type")]
    pub source_type: String,
    /// The schema 2 kind a launch policy grants it with.
    pub kind: String,
    /// `required`, or `optional` for an `Option of` grant parameter (language 0.0.3).
    pub necessity: String,
    /// The resource shapes this host accepts for the kind.
    pub selectors: Vec<String>,
    /// The actions this host accepts for the kind.
    pub actions: Vec<String>,
    /// Why the program needs the grant, from its documentation, when it says.
    pub purpose: Option<String>,
}

/// The schema 2 kind for an entry parameter's source type.
pub fn kind_of(source_type: &str) -> Option<&'static str> {
    super::document::KINDS
        .into_iter()
        .find(|kind| super::source_type(kind) == source_type)
}

fn shapes(kind: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match kind {
        "file-read" => (&["file", "folder"], &["read", "inspect", "list"]),
        "file-write" => (
            &["file", "folder"],
            &["create", "replace", "rename", "remove"],
        ),
        "console" => (&[], &["read", "write"]),
        "environment" => (&["names"], &[]),
        "application_urls" => (&["namespace"], &[]),
        "http-client" => (
            &["origin", "any origin"],
            &["request", "send-body", "receive-body"],
        ),
        "http-server" => (&["listen", "peers"], &["listen", "respond"]),
        "database" => (
            &["database", "any database"],
            &["read", "write", "create", "migrate"],
        ),
        _ => (&[], &[]),
    }
}

impl Description {
    /// The description of an entry, from its grant parameters as `(label, source type)` and
    /// the purpose its documentation gives each label.
    pub fn new(
        language: &str,
        entry: &str,
        arguments: bool,
        grants: &[(String, String)],
        purpose: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let grants = grants
            .iter()
            .map(|(label, source_type)| {
                let (necessity, inner) = match source_type.strip_prefix("Option of ") {
                    Some(inner) => ("optional", inner),
                    None => ("required", source_type.as_str()),
                };
                let kind = kind_of(inner).unwrap_or("unsupported");
                let (selectors, actions) = shapes(kind);
                Requirement {
                    label: label.clone(),
                    source_type: source_type.clone(),
                    kind: kind.to_owned(),
                    necessity: necessity.to_owned(),
                    selectors: selectors.iter().map(|s| (*s).to_owned()).collect(),
                    actions: actions.iter().map(|s| (*s).to_owned()).collect(),
                    purpose: purpose(label),
                }
            })
            .collect();
        Self {
            schema: 1,
            language: language.to_owned(),
            entry: entry.to_owned(),
            arguments,
            grants,
        }
    }

    /// The description's canonical JSON: the bytes an executable embeds.
    pub fn encode(&self) -> String {
        let value = serde_json::to_value(self).expect("a description serializes");
        super::canonical_json(&value)
    }

    /// Reads embedded bytes. A wrong schema, an unknown field or oversized bytes are refused.
    pub fn decode(bytes: &[u8]) -> Result<Self, HostError> {
        let refuse = |detail: String| {
            let mut error = HostError::requirement(
                Reason::GrantRequest,
                "read the permission description",
                "The executable's permission description cannot be read.",
                "Rebuild the program with this toolchain; a launch reads only descriptions it understands.",
            );
            error.fact(FactValue::Syntax {
                expected: vec!["permission description schema 1".into()],
                found: detail,
            });
            error
        };
        if bytes.len() > MAXIMUM_DESCRIPTION_BYTES {
            return Err(refuse(format!("{} bytes", bytes.len())));
        }
        let description: Self =
            serde_json::from_slice(bytes).map_err(|error| refuse(error.to_string()))?;
        if description.schema != 1 {
            return Err(refuse(format!("schema {}", description.schema)));
        }
        Ok(description)
    }

    /// The grant parameters as `(label, source type)`, for evaluating a launch.
    pub fn parameters(&self) -> Vec<(String, String)> {
        self.grants
            .iter()
            .map(|grant| (grant.label.clone(), grant.source_type.clone()))
            .collect()
    }

    /// The description as text, one block per grant.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Language {}; entry `{}`{}.",
            self.language,
            self.entry,
            if self.arguments {
                ", which takes the program's arguments"
            } else {
                ""
            }
        );
        if self.grants.is_empty() {
            let _ = writeln!(out, "\nThe program needs no grants.");
        }
        for grant in &self.grants {
            let _ = writeln!(
                out,
                "\n{}: {} ({}), {}",
                grant.label, grant.kind, grant.source_type, grant.necessity
            );
            if let Some(purpose) = &grant.purpose {
                let _ = writeln!(out, "  purpose    {purpose}");
            }
            if !grant.selectors.is_empty() {
                let _ = writeln!(out, "  resources  {}", grant.selectors.join(" or "));
            }
            if !grant.actions.is_empty() {
                let _ = writeln!(out, "  actions    {}", grant.actions.join(", "));
            }
        }
        out
    }
}
