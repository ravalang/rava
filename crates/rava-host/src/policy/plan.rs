//! A plan: what a launch would grant, stated before anything runs, as text and as data.
use serde::Serialize;
use std::fmt::Write as _;

/// An effective limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitValue {
    AtMost(u64),
    /// A metered counter the runner set to `"unlimited"`.
    Unlimited,
    /// Local IO with no cumulative total.
    NoTotal,
}
impl LimitValue {
    pub fn finite(self) -> Option<u64> {
        match self {
            Self::AtMost(n) => Some(n),
            _ => None,
        }
    }
}

/// Where an effective limit comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitOrigin {
    Profile,
    Policy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanLimit {
    pub name: &'static str,
    pub value: LimitValue,
    pub origin: LimitOrigin,
}

/// Where a binding comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "source")]
pub enum Origin {
    Policy {
        document: String,
        line: usize,
    },
    Flag {
        option: &'static str,
    },
    /// An optional label the launch leaves without a grant.
    Unbound,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanEntry {
    /// The entry parameter's label.
    pub label: String,
    /// The grant's name in the policy, or the flag that gave it.
    pub grant: String,
    pub origin: Origin,
    /// The schema 2 kind.
    pub kind: &'static str,
    /// The absolute resource, for grants that name one.
    pub resource: Option<String>,
    /// `file`, `folder tree` or `folder entries`, for file grants.
    pub scope: Option<&'static str>,
    pub actions: Vec<&'static str>,
    /// Further rows a kind shows in full, such as an HTTP grant's methods and addresses.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<(&'static str, String)>,
    pub limits: Vec<PlanLimit>,
    /// Seconds the grant lasts from launch; `None` is the launch session.
    pub lifetime_seconds: Option<u64>,
    /// Reasons this grant is broad, such as a whole folder tree.
    pub broad: Vec<&'static str>,
    /// Why an optional label receives `absent`: unbound, or the reason its grant could not be
    /// installed. `None` for a label that receives its grant.
    pub absent: Option<String>,
}

impl PlanEntry {
    /// An optional label that receives `absent`, for `reason`.
    pub(crate) fn absent(
        label: &str,
        grant: &str,
        origin: Origin,
        kind: &'static str,
        reason: String,
    ) -> Self {
        Self {
            label: label.to_owned(),
            grant: grant.to_owned(),
            origin,
            kind,
            resource: None,
            scope: None,
            actions: Vec::new(),
            details: Vec::new(),
            limits: Vec::new(),
            lifetime_seconds: None,
            broad: Vec::new(),
            absent: Some(reason),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub profile: &'static str,
    pub profile_identity: String,
    pub enforcement: &'static str,
    pub entries: Vec<PlanEntry>,
    /// Destinations no HTTP grant of the launch may reach, with the list each comes from;
    /// empty when the launch has no HTTP grant.
    pub protected: Vec<(String, &'static str)>,
}

impl Plan {
    /// The plan as text, one block per entry label.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Profile {} ({}): {}.",
            self.profile,
            &self.profile_identity[..12.min(self.profile_identity.len())],
            self.enforcement
        );
        if self.entries.is_empty() {
            let _ = writeln!(out, "\nThe program receives no grants.");
        }
        for entry in &self.entries {
            let origin = match &entry.origin {
                Origin::Policy { document, line } => format!("{document} line {line}"),
                Origin::Flag { option } => (*option).to_owned(),
                Origin::Unbound => "no binding".to_owned(),
            };
            if let Some(reason) = &entry.absent {
                let _ = writeln!(
                    out,
                    "\n{}: optional {}, absent ({origin}): {reason}",
                    entry.label, entry.kind
                );
                continue;
            }
            let _ = writeln!(
                out,
                "\n{}: {} grant `{}`, from {origin}",
                entry.label, entry.kind, entry.grant
            );
            if let Some(resource) = &entry.resource {
                let scope = entry.scope.map(|s| format!(" ({s})")).unwrap_or_default();
                let _ = writeln!(out, "  resource  {resource}{scope}");
            }
            if !entry.actions.is_empty() {
                let _ = writeln!(out, "  actions   {}", entry.actions.join(", "));
            }
            for (name, value) in &entry.details {
                let _ = writeln!(out, "  {name:<10}{value}");
            }
            for (index, limit) in entry.limits.iter().enumerate() {
                let value = match limit.value {
                    LimitValue::AtMost(n) => n.to_string(),
                    LimitValue::Unlimited => "unlimited".into(),
                    LimitValue::NoTotal => "no total".into(),
                };
                let origin = match limit.origin {
                    LimitOrigin::Profile => "profile",
                    LimitOrigin::Policy => "policy",
                };
                let head = if index == 0 {
                    "  limits    "
                } else {
                    "            "
                };
                let _ = writeln!(out, "{head}{}: {value} ({origin})", limit.name);
            }
            match entry.lifetime_seconds {
                Some(seconds) => {
                    let _ = writeln!(out, "  lifetime  {seconds} s (policy)");
                }
                None => {
                    let _ = writeln!(out, "  lifetime  launch session");
                }
            }
            if !entry.broad.is_empty() {
                let _ = writeln!(out, "  broad     {}", entry.broad.join("; "));
            }
        }
        if !self.protected.is_empty() {
            let _ = writeln!(out);
            let _ = writeln!(out, "protected destinations, refused under every grant:");
            for (destination, list) in &self.protected {
                let _ = writeln!(out, "  {destination} ({list})");
            }
        }
        out
    }
}
