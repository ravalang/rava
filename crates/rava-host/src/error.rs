//! Host failures carry authority, lifecycle and operation evidence to launchers.
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostError(Box<Diagnostic>);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantState {
    Unknown,
    ForeignHost,
    Revoked,
    /// The grant's slot was reclaimed and may hold another grant.
    Stale,
    /// The grant's lifetime has ended.
    Expired,
    WrongKind,
    ProviderRevoked,
    TaskRevoked,
}
impl GrantState {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::ForeignHost => "foreign_host",
            Self::Revoked => "revoked",
            Self::Stale => "stale",
            Self::Expired => "expired",
            Self::WrongKind => "wrong_kind",
            Self::ProviderRevoked => "provider_revoked",
            Self::TaskRevoked => "task_revoked",
        }
    }
}
impl HostError {
    pub fn diagnostic(&self, code: &'static str) -> Diagnostic {
        let mut d = (*self.0).clone();
        d.code = code;
        d
    }
    pub fn requirement(
        reason: Reason,
        operation: &str,
        headline: impl Into<String>,
        requirement: impl Into<String>,
    ) -> Self {
        let requirement = requirement.into();
        let mut e = Explanation::new(reason);
        e.fact(FactValue::Operation(operation.into()), None);
        e.fact(
            FactValue::Requirement {
                rule: "R072".into(),
                detail: requirement.clone(),
            },
            None,
        );
        let mut d = Diagnostic::error("E_GRANT", headline).explained(e);
        d.rule = Some("R072");
        d.notes.push(requirement);
        Self(Box::new(d))
    }
    pub fn state(operation: &str, state: &str, required: &str) -> Self {
        let mut e = Self::requirement(
            Reason::HostState,
            operation,
            format!("`{operation}` is unavailable while {state}."),
            required,
        );
        e.fact(FactValue::Name {
            spelling: state.into(),
            namespace: "host state".into(),
        });
        e
    }
    pub fn grant(
        name: Option<&str>,
        required: &str,
        available: Option<&str>,
        state: GrantState,
    ) -> Self {
        let subject = name.map_or_else(|| "This grant".into(), |s| format!("Grant `{s}`"));
        let detail = match state {
            GrantState::Unknown | GrantState::ForeignHost | GrantState::Stale => {
                "Use a live capability issued by this program's host."
            }
            GrantState::Expired => {
                "Its lifetime has ended. The runner grants it again for a new launch."
            }
            GrantState::WrongKind => {
                "Pass a capability of the required kind through the matching argument label."
            }
            _ => {
                "This authority has been revoked. The host must explicitly issue new authority before this operation can run."
            }
        };
        let headline = match state {
            GrantState::WrongKind => format!(
                "{subject} provides {}, but this operation requires {required}.",
                available.unwrap_or("another capability")
            ),
            GrantState::Unknown => format!("{subject} is not registered with this host."),
            GrantState::ForeignHost => format!("{subject} belongs to another host."),
            GrantState::Stale => format!("{subject} no longer exists; its slot was reclaimed."),
            GrantState::Expired => format!("{subject} has expired."),
            _ => format!("{subject} has been revoked."),
        };
        let mut e = Self::requirement(Reason::GrantValidity, "validate grant", headline, detail);
        e.fact(FactValue::Authority {
            grant: name.map(str::to_owned),
            required: required.into(),
            available: available.map(str::to_owned),
            state: state.name().into(),
        });
        e
    }
    pub fn selection(label: &str, required: &str, available: &[String], detail: &str) -> Self {
        let mut e = Self::requirement(
            Reason::GrantSelection,
            "select entry grants",
            format!("The entry argument `{label}:` needs {required}."),
            detail,
        );
        if !available.is_empty() {
            e.0.notes
                .insert(0, format!("Available here: {}.", available.join(", ")));
        }
        e.fact(FactValue::Name {
            spelling: label.into(),
            namespace: "entry label".into(),
        });
        e.fact(FactValue::Alternatives {
            namespace: "grant selection".into(),
            owner: Some(label.into()),
            names: available.to_vec(),
        });
        e
    }
    pub fn request(name: &str, field: &str, requirement: &str) -> Self {
        let mut e = Self::requirement(
            Reason::GrantRequest,
            "create grant",
            format!("Grant `{name}` has an incompatible `{field}` request."),
            requirement,
        );
        e.fact(FactValue::Name {
            spelling: name.into(),
            namespace: "grant".into(),
        });
        e.fact(FactValue::Selection {
            path: field.into(),
            segment: 0,
            owner: name.into(),
            traversed: vec![field.into()],
        });
        e
    }
    pub fn resource(operation: &str, resource: &str, state: &str, requirement: &str) -> Self {
        let mut e = Self::requirement(
            Reason::HostOwnership,
            operation,
            format!("`{operation}` cannot use {resource}: {state}."),
            requirement,
        );
        e.fact(FactValue::Name {
            spelling: resource.into(),
            namespace: "task-local resource".into(),
        });
        e
    }
    pub fn effects(operation: &str, required: Vec<String>, available: Vec<String>) -> Self {
        let mut e = Self::requirement(
            Reason::RequiredEffects,
            operation,
            format!("`{operation}` exceeds the active function's effects."),
            "Declare the required effects in the calling function and pass its capabilities explicitly.",
        );
        e.fact(FactValue::Effects {
            required,
            available,
        });
        e
    }
    pub fn stack(size: usize) -> Self {
        let mut e = Self::state(
            "query task stack",
            "the host returned an unsupported stack",
            "A task needs a valid native stack of at least 1048576 bytes.",
        );
        e.fact(FactValue::Bounds {
            domain: "task stack bytes".into(),
            minimum: Some("1048576".into()),
            maximum: None,
            observed: size.to_string(),
        });
        e
    }
    pub fn limit(operation: &str, resource: &str, maximum: usize, observed: usize) -> Self {
        let mut e = Self::requirement(
            Reason::HostLimit,
            operation,
            format!("`{operation}` needs {observed} {resource}; the host allows {maximum}."),
            "Reduce this operation's demand or request a sufficient bound from the host.",
        );
        e.fact(FactValue::Budget {
            name: resource.into(),
            maximum: Some(maximum as u64),
            observed: Some(observed as u64),
        });
        e
    }
    pub fn io(operation: &str, path: Option<&Path>, error: &std::io::Error) -> Self {
        let mut e = Self::requirement(
            Reason::HostIo,
            operation,
            format!("The host could not {operation}."),
            "Check the affected path and the host's access before starting this operation again.",
        );
        e.fact(FactValue::External {
            operation: operation.into(),
            detail: error.to_string(),
        });
        if let Some(path) = path {
            e.fact(FactValue::Source {
                name: path.display().to_string(),
                byte_offset: None,
                byte_length: None,
            });
        }
        e.0.notes.insert(
            0,
            path.map_or_else(
                || error.to_string(),
                |p| format!("{}: {error}", p.display()),
            ),
        );
        e
    }
    pub fn internal(operation: &str, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        let mut e = Self::requirement(
            Reason::HostInvariant,
            operation,
            format!("The host could not continue `{operation}`."),
            "Keep this program and report the failure to the Rava compiler project.",
        );
        e.fact(FactValue::External {
            operation: operation.into(),
            detail: detail.clone(),
        });
        e.0.notes.insert(0, detail);
        e
    }
    pub fn fact(&mut self, value: FactValue) {
        if let Some(e) = &mut self.0.explanation {
            e.fact(value, None);
        }
    }
}
impl From<rava_services::configuration::ConfigError> for HostError {
    fn from(error: rava_services::configuration::ConfigError) -> Self {
        Self(Box::new(error.diagnostic("E_GRANT")))
    }
}
impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.0.message, self.0.notes.join(" "))
    }
}
impl std::error::Error for HostError {}
