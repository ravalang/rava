//! Provider configuration failures retain the field and its violated contract.
//! Values may contain credentials or personal data; evidence keeps their kind,
//! bounds and relationships, never the rejected payload.
use rava_source::{
    Diagnostic,
    diagnostic::{Explanation, FactValue, Reason},
};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Missing {
        expected: String,
    },
    Unknown {
        accepted: Vec<String>,
    },
    Type {
        expected: String,
        found: String,
    },
    Constraint {
        contract: String,
        requirement: String,
    },
    Choice {
        accepted: Vec<String>,
    },
    Bounds {
        minimum: u64,
        maximum: u64,
        observed: Option<u64>,
    },
    Duplicate,
    Relationship {
        fields: Vec<String>,
        requirement: String,
    },
    Secret,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub path: Vec<String>,
    pub problem: Problem,
}
impl ConfigError {
    fn new(path: &str, problem: Problem) -> Self {
        Self {
            path: path.split('.').map(str::to_owned).collect(),
            problem,
        }
    }
    pub fn missing(path: &str, expected: &str) -> Self {
        Self::new(
            path,
            Problem::Missing {
                expected: expected.into(),
            },
        )
    }
    pub fn unknown(path: &str, accepted: &[&str]) -> Self {
        Self::new(
            path,
            Problem::Unknown {
                accepted: accepted.iter().map(|s| (*s).into()).collect(),
            },
        )
    }
    pub fn typed(path: &str, value: Option<&Value>, expected: &str) -> Self {
        Self::new(
            path,
            Problem::Type {
                expected: expected.into(),
                found: kind(value).into(),
            },
        )
    }
    pub fn constraint(path: &str, contract: &str, requirement: impl Into<String>) -> Self {
        Self::new(
            path,
            Problem::Constraint {
                contract: contract.into(),
                requirement: requirement.into(),
            },
        )
    }
    pub fn choice(path: &str, accepted: &[&str]) -> Self {
        Self::new(
            path,
            Problem::Choice {
                accepted: accepted.iter().map(|s| (*s).into()).collect(),
            },
        )
    }
    pub fn bounds(path: &str, minimum: u64, maximum: u64, observed: Option<u64>) -> Self {
        Self::new(
            path,
            Problem::Bounds {
                minimum,
                maximum,
                observed,
            },
        )
    }
    pub fn duplicate(path: &str) -> Self {
        Self::new(path, Problem::Duplicate)
    }
    pub fn relationship(path: &str, fields: &[&str], requirement: impl Into<String>) -> Self {
        Self::new(
            path,
            Problem::Relationship {
                fields: fields.iter().map(|s| (*s).into()).collect(),
                requirement: requirement.into(),
            },
        )
    }
    pub fn secret(path: &[String]) -> Self {
        Self {
            path: path.to_vec(),
            problem: Problem::Secret,
        }
    }
    pub fn at(mut self, prefix: &[String]) -> Self {
        self.path.splice(0..0, prefix.iter().cloned());
        self
    }
    pub fn with_path(mut self, path: Vec<String>) -> Self {
        self.path = path;
        self
    }
    pub fn diagnostic(&self, code: &'static str) -> Diagnostic {
        let path = self.path.join(" → ");
        let (reason, requirement) = match &self.problem {
            Problem::Missing { expected } => (Reason::ServiceConfigMissing, format!("Add {expected} here.")),
            Problem::Unknown { accepted } => (Reason::ServiceConfigUnknown, format!("Use one of these fields: {}.", accepted.join(", "))),
            Problem::Type { expected, found } => (Reason::ServiceConfigType, format!("This field needs {expected}; the supplied value is {found}.")),
            Problem::Constraint { requirement, .. } => (Reason::ServiceConfigValue, requirement.clone()),
            Problem::Choice { accepted } => (Reason::ServiceConfigChoice, format!("Choose {}.", accepted.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(" or "))),
            Problem::Bounds { minimum, maximum, .. } => (Reason::ServiceConfigBounds, format!("Use an integer from {minimum} to {maximum}.")),
            Problem::Duplicate => (Reason::ServiceConfigDuplicate, "Keep each normalized value once.".into()),
            Problem::Relationship { requirement, .. } => (Reason::ServiceConfigRelationship, requirement.clone()),
            Problem::Secret => (Reason::ServiceConfigSecret, "Keep credentials in the host credential store and refer to them through `credential_env`.".into()),
        };
        let mut e = Explanation::new(reason);
        e.source_presentation = rava_source::diagnostic::SourcePresentation::LocationOnly;
        e.fact(
            FactValue::Selection {
                path: path.clone(),
                segment: self.path.len().saturating_sub(1),
                owner: "provider configuration".into(),
                traversed: self.path.clone(),
            },
            None,
        );
        e.fact(
            FactValue::Requirement {
                rule: "R062".into(),
                detail: requirement.clone(),
            },
            None,
        );
        match &self.problem {
            Problem::Type { expected, found } => {
                e.fact(
                    FactValue::Syntax {
                        expected: vec![expected.clone()],
                        found: found.clone(),
                    },
                    None,
                );
            }
            Problem::Unknown { accepted } | Problem::Choice { accepted } => {
                e.fact(
                    FactValue::Alternatives {
                        namespace: "configuration".into(),
                        owner: Some(path.clone()),
                        names: accepted.clone(),
                    },
                    None,
                );
            }
            Problem::Bounds {
                minimum,
                maximum,
                observed,
            } => {
                e.fact(
                    FactValue::Bounds {
                        domain: path.clone(),
                        minimum: Some(minimum.to_string()),
                        maximum: Some(maximum.to_string()),
                        observed: observed
                            .map_or_else(|| "not an unsigned integer".into(), |n| n.to_string()),
                    },
                    None,
                );
            }
            Problem::Relationship { fields, .. } => {
                e.fact(
                    FactValue::Labels {
                        accepted: fields.clone(),
                        supplied: fields.clone(),
                    },
                    None,
                );
            }
            Problem::Constraint { contract, .. } => {
                e.fact(
                    FactValue::Name {
                        spelling: contract.clone(),
                        namespace: "configuration contract".into(),
                    },
                    None,
                );
            }
            _ => {}
        }
        let message = match &self.problem {
            Problem::Missing { .. } => {
                format!("`{path}` is missing from the provider configuration.")
            }
            Problem::Unknown { .. } => {
                format!("`{path}` is not a field of this provider configuration.")
            }
            Problem::Duplicate => format!("`{path}` repeats a value already configured."),
            Problem::Secret => format!("`{path}` would store credentials in the manifest."),
            Problem::Type { expected, found } => {
                format!("`{path}` needs {expected}, but contains {found}.")
            }
            Problem::Bounds {
                observed: Some(n), ..
            } => format!("`{path}` is {n}, outside its supported range."),
            Problem::Bounds { observed: None, .. } => {
                format!("`{path}` needs an unsigned integer.")
            }
            Problem::Choice { .. } => format!("`{path}` needs a supported setting."),
            Problem::Relationship { .. } => {
                format!("`{path}` conflicts with another provider setting.")
            }
            Problem::Constraint { .. } => {
                format!("`{path}` does not meet this field's requirements.")
            }
        };
        let mut d = Diagnostic::error(code, message).explained(e);
        d.rule = Some("R062");
        d.notes.push(requirement);
        d
    }
}
pub fn kind(value: Option<&Value>) -> &'static str {
    match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "Bool",
        Some(Value::Number(_)) => "Number",
        Some(Value::String(_)) => "String",
        Some(Value::Array(_)) => "a list",
        Some(Value::Object(_)) => "a table",
    }
}
impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let d = self.diagnostic("E_GRANT");
        write!(f, "{} {}", d.message, d.notes.join(" "))
    }
}
impl std::error::Error for ConfigError {}
