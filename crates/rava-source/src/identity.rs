//! Structured, snapshot-owned identities shared by diagnostics and tooling.
//!
//! These records identify declarations. Names used for rendering never establish
//! a declaration's origin, generic arguments, visibility or authority.
pub use crate::package_identity::wire::IdentityWireContext;
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

pub type Digest = String;

// An absent field differs from the explicit null used by the wire contract.
fn required_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "origin", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModuleIdentity {
    Project {
        domain: String,
    },
    Local {
        instance: Digest,
        domain: String,
    },
    Published {
        instance: Digest,
        domain: String,
    },
    Standalone {
        #[serde(deserialize_with = "required_option")]
        domain: Option<String>,
    },
    Core {
        catalog_digest: Digest,
    },
    Standard {
        bundle_digest: Digest,
        domain: String,
    },
}
impl ModuleIdentity {
    /// Authored domain for presentation; complete owner equality uses this enum.
    pub fn domain(&self) -> Option<&str> {
        match self {
            Self::Project { domain }
            | Self::Local { domain, .. }
            | Self::Published { domain, .. }
            | Self::Standard { domain, .. } => Some(domain),
            Self::Standalone { domain } => domain.as_deref(),
            Self::Core { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Record,
    Variant,
    Alias,
    Noun,
    Members,
    Rule,
    Constant,
    Field,
    Case,
    Builtin,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolKey {
    pub module: ModuleIdentity,
    pub kind: SymbolKind,
    pub name: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InlineParameter {
    pub label: String,
    #[serde(rename = "type")]
    pub ty: InlineType,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InlineType {
    Named {
        declaration: SymbolKey,
        arguments: Vec<InlineType>,
        opaque: bool,
    },
    Parameter {
        owner: SymbolKey,
        ordinal: usize,
    },
    Function {
        parameters: Vec<InlineParameter>,
        result: Box<InlineType>,
        effects: Vec<String>,
    },
    Validated {
        value: Box<InlineType>,
        rule: SymbolKey,
        fingerprint: Digest,
    },
    Opaque {
        token: usize,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicTypeIdentity {
    #[serde(deserialize_with = "required_option")]
    pub snapshot: Option<Digest>,
    pub form: InlineType,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicCaseIdentity {
    #[serde(deserialize_with = "required_option")]
    pub snapshot: Option<Digest>,
    pub key: SymbolKey,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicOperationIdentity {
    #[serde(deserialize_with = "required_option")]
    pub snapshot: Option<Digest>,
    pub key: SymbolKey,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityError {
    Digest,
    Name,
    Kind,
    MissingSnapshot,
    Effects,
    Limit,
    Encoding,
}
impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Digest => "identity digest must be lowercase SHA-256",
            Self::Name => "identity declaration name is invalid",
            Self::Kind => "identity declaration kind is inconsistent",
            Self::MissingSnapshot => "project identity requires its source snapshot",
            Self::Effects => "identity effects must be supported, sorted and unique",
            Self::Limit => "identity exceeds the admitted size",
            Self::Encoding => "identity cannot be encoded",
        })
    }
}
impl std::error::Error for IdentityError {}

pub fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn name(value: &str) -> Result<(), IdentityError> {
    if value.is_empty() || value.chars().any(char::is_control) {
        Err(IdentityError::Name)
    } else {
        Ok(())
    }
}
fn digest(value: &str) -> Result<(), IdentityError> {
    valid_digest(value)
        .then_some(())
        .ok_or(IdentityError::Digest)
}
struct Admission {
    bytes: usize,
    limit: usize,
    nodes: usize,
    project: bool,
}
impl Admission {
    fn new(limit: usize) -> Self {
        Self {
            bytes: 0,
            limit,
            nodes: 0,
            project: false,
        }
    }
    fn text(&mut self, value: &str) -> Result<(), IdentityError> {
        self.bytes = self
            .bytes
            .checked_add(value.len())
            .filter(|n| *n <= self.limit)
            .ok_or(IdentityError::Limit)?;
        Ok(())
    }
    fn quantity(&mut self, value: usize) -> Result<(), IdentityError> {
        let digits = if value == 0 {
            1
        } else {
            value.ilog10() as usize + 1
        };
        self.bytes = self
            .bytes
            .checked_add(digits)
            .filter(|n| *n <= self.limit)
            .ok_or(IdentityError::Limit)?;
        Ok(())
    }
    fn key(&mut self, key: &SymbolKey) -> Result<(), IdentityError> {
        match &key.module {
            ModuleIdentity::Project { domain } => {
                self.project = true;
                self.text(domain)?;
                name(domain)?;
            }
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                digest(instance)?;
                self.text(instance)?;
                self.text(domain)?;
                if !crate::package_identity::valid_domain(domain) {
                    return Err(IdentityError::Name);
                }
            }
            ModuleIdentity::Standalone { domain } => {
                self.project = true;
                if let Some(domain) = domain {
                    self.text(domain)?;
                    name(domain)?;
                }
            }
            ModuleIdentity::Core { catalog_digest } => {
                digest(catalog_digest)?;
                self.text(catalog_digest)?;
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => {
                digest(bundle_digest)?;
                self.text(domain)?;
                name(domain)?;
                if !domain.starts_with("Rava.") {
                    return Err(IdentityError::Name);
                }
                self.text(bundle_digest)?;
            }
        }
        if key.name.is_empty() || key.name.len() > 256 {
            return Err(IdentityError::Name);
        }
        for part in &key.name {
            self.text(part)?;
            name(part)?;
        }
        Ok(())
    }
    fn ty(&mut self, ty: &InlineType, depth: usize) -> Result<(), IdentityError> {
        self.nodes += 1;
        if self.nodes > 65_536 || depth > 128 {
            return Err(IdentityError::Limit);
        }
        match ty {
            InlineType::Named {
                declaration,
                arguments,
                ..
            } => {
                if !matches!(
                    declaration.kind,
                    SymbolKind::Record
                        | SymbolKind::Variant
                        | SymbolKind::Alias
                        | SymbolKind::Builtin
                ) {
                    return Err(IdentityError::Kind);
                }
                self.key(declaration)?;
                for arg in arguments {
                    self.ty(arg, depth + 1)?;
                }
            }
            InlineType::Parameter { owner, ordinal } => {
                self.key(owner)?;
                self.quantity(*ordinal)?;
            }
            InlineType::Function {
                parameters,
                result,
                effects,
            } => {
                // Language 0.2 adds Environment and Secret (Design 112); the
                // compiler and the core check a program's profile.
                if parameters.len() > 256 || effects.len() > 10 {
                    return Err(IdentityError::Limit);
                }
                for parameter in parameters {
                    self.text(&parameter.label)?;
                    name(&parameter.label)?;
                    self.ty(&parameter.ty, depth + 1)?;
                }
                self.ty(result, depth + 1)?;
                for effect in effects {
                    self.text(effect)?;
                    if ![
                        "FileRead",
                        "FileWrite",
                        "Network",
                        "Clock",
                        "Random",
                        "Console",
                        "State",
                        "Task",
                        "Environment",
                        "Secret",
                    ]
                    .contains(&effect.as_str())
                    {
                        return Err(IdentityError::Effects);
                    }
                }
                if effects.windows(2).any(|pair| pair[0] >= pair[1]) {
                    return Err(IdentityError::Effects);
                }
            }
            InlineType::Validated {
                value,
                rule,
                fingerprint,
            } => {
                if rule.kind != SymbolKind::Rule {
                    return Err(IdentityError::Kind);
                }
                self.ty(value, depth + 1)?;
                self.key(rule)?;
                digest(fingerprint)?;
                self.text(fingerprint)?;
            }
            InlineType::Opaque { token } => self.quantity(*token)?,
        }
        Ok(())
    }
    fn snapshot(&mut self, snapshot: &Option<Digest>) -> Result<(), IdentityError> {
        if let Some(snapshot) = snapshot {
            digest(snapshot)?;
            self.text(snapshot)?;
        } else if self.project {
            return Err(IdentityError::MissingSnapshot);
        }
        Ok(())
    }
}

impl SymbolKey {
    pub fn validate(&self) -> Result<(), IdentityError> {
        Admission::new(usize::MAX).key(self)
    }
    pub fn field_bytes(&self, limit: usize) -> Result<usize, IdentityError> {
        let mut a = Admission::new(limit);
        a.key(self)?;
        Ok(a.bytes)
    }
}
impl PublicTypeIdentity {
    pub fn validate(&self) -> Result<(), IdentityError> {
        self.field_bytes(usize::MAX).map(|_| ())
    }
    pub fn field_bytes(&self, limit: usize) -> Result<usize, IdentityError> {
        let mut a = Admission::new(limit);
        a.ty(&self.form, 0)?;
        a.snapshot(&self.snapshot)?;
        Ok(a.bytes)
    }
}
impl InlineType {
    /// Internal checked forms retain their declaration identities. Snapshot
    /// attachment is required when a public evidence identity is constructed.
    pub fn validate(&self) -> Result<(), IdentityError> {
        self.field_bytes(usize::MAX).map(|_| ())
    }
    pub fn field_bytes(&self, limit: usize) -> Result<usize, IdentityError> {
        let mut admission = Admission::new(limit);
        admission.ty(self, 0)?;
        Ok(admission.bytes)
    }
}
macro_rules! symbol_identity {
    ($ty:ty, $kind:pat) => {
        impl $ty {
            pub fn validate(&self) -> Result<(), IdentityError> {
                self.field_bytes(usize::MAX).map(|_| ())
            }
            pub fn field_bytes(&self, limit: usize) -> Result<usize, IdentityError> {
                if !matches!(self.key.kind, $kind)
                    || self.key.kind == SymbolKind::Case && self.key.name.len() < 2
                {
                    return Err(IdentityError::Kind);
                }
                let mut a = Admission::new(limit);
                a.key(&self.key)?;
                a.snapshot(&self.snapshot)?;
                Ok(a.bytes)
            }
        }
    };
}
symbol_identity!(PublicCaseIdentity, SymbolKind::Case);
symbol_identity!(PublicOperationIdentity, SymbolKind::Function);

struct CountWriter {
    bytes: usize,
    limit: usize,
}
impl Write for CountWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(bytes.len())
            .filter(|n| *n <= self.limit)
            .ok_or_else(|| io::Error::other("identity byte limit"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
macro_rules! encoding {
    ($($ty:ty),*) => { $(
        impl $ty {
            /// Count UTF-8 JSON bytes without constructing a Value or cloning fields.
            pub fn encoded_len(&self, limit: usize) -> Result<usize, IdentityError> {
                self.field_bytes(limit)?;
                let mut writer = CountWriter { bytes: 0, limit };
                serde_json::to_writer(&mut writer, self).map_err(|_| IdentityError::Limit)?;
                Ok(writer.bytes)
            }
            pub fn to_json(&self) -> Result<serde_json::Value, IdentityError> {
                self.validate()?;
                serde_json::to_value(self).map_err(|_| IdentityError::Encoding)
            }
        }
    )* };
}
encoding!(
    InlineType,
    SymbolKey,
    PublicTypeIdentity,
    PublicCaseIdentity,
    PublicOperationIdentity
);

#[cfg(test)]
mod tests {
    use super::*;
    fn named(module: ModuleIdentity) -> InlineType {
        InlineType::Named {
            declaration: SymbolKey {
                module,
                kind: SymbolKind::Record,
                name: vec!["Value".into()],
            },
            arguments: vec![],
            opaque: false,
        }
    }
    #[test]
    fn nested_project_argument_requires_snapshot_and_preserves_origin() {
        let inner = named(ModuleIdentity::Project {
            domain: "Application".into(),
        });
        let mut outer = named(ModuleIdentity::Standard {
            bundle_digest: "a".repeat(64),
            domain: "Rava.Failure".into(),
        });
        if let InlineType::Named { arguments, .. } = &mut outer {
            arguments.push(inner);
        }
        let mut identity = PublicTypeIdentity {
            snapshot: None,
            form: outer,
        };
        assert_eq!(identity.validate(), Err(IdentityError::MissingSnapshot));
        identity.snapshot = Some("b".repeat(64));
        assert!(identity.validate().is_ok());
        let value = identity.to_json().unwrap();
        assert_eq!(
            value["form"]["arguments"][0]["declaration"]["module"]["origin"],
            "project"
        );
    }
    #[test]
    fn wire_is_strict_and_size_is_checked_without_copying_payloads() {
        let identity = PublicTypeIdentity {
            snapshot: None,
            form: named(ModuleIdentity::Core {
                catalog_digest: "a".repeat(64),
            }),
        };
        let encoded = serde_json::to_vec(&identity).unwrap();
        assert_eq!(identity.encoded_len(encoded.len()).unwrap(), encoded.len());
        assert_eq!(
            identity.encoded_len(encoded.len() - 1),
            Err(IdentityError::Limit)
        );
        assert_eq!(identity.field_bytes(63), Err(IdentityError::Limit));
        let mut value = identity.to_json().unwrap();
        value["extra"] = true.into();
        assert!(serde_json::from_value::<PublicTypeIdentity>(value).is_err());
        assert!(
            serde_json::from_str::<PublicTypeIdentity>(
                "{\"snapshot\":null,\"snapshot\":null,\"form\":{\"kind\":\"opaque\",\"token\":0}}"
            )
            .is_err()
        );
    }
    #[test]
    fn required_nullable_fields_and_case_owners_are_validated() {
        assert!(
            serde_json::from_str::<PublicTypeIdentity>(r#"{"form":{"kind":"opaque","token":0}}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<ModuleIdentity>(r#"{"origin":"standalone"}"#).is_err());
        assert!(
            serde_json::from_str::<ModuleIdentity>(r#"{"origin":"standalone","domain":null}"#)
                .is_ok()
        );
        let mut case = PublicCaseIdentity {
            snapshot: Some("a".repeat(64)),
            key: SymbolKey {
                module: ModuleIdentity::Project {
                    domain: "Application".into(),
                },
                kind: SymbolKind::Case,
                name: vec!["Present".into()],
            },
        };
        assert_eq!(case.validate(), Err(IdentityError::Kind));
        case.key.name.insert(0, "Value".into());
        assert!(case.validate().is_ok());
        let huge = PublicTypeIdentity {
            snapshot: None,
            form: named(ModuleIdentity::Project {
                domain: "x".repeat(65_536),
            }),
        };
        assert_eq!(huge.field_bytes(32_768), Err(IdentityError::Limit));
        assert_eq!(huge.encoded_len(32_768), Err(IdentityError::Limit));
    }

    #[test]
    fn opaque_tokens_reveal_only_report_local_identity() {
        let identity = PublicTypeIdentity {
            snapshot: None,
            form: InlineType::Opaque { token: 3 },
        };
        assert_eq!(
            identity.to_json().unwrap(),
            serde_json::json!({"snapshot":null,"form":{"kind":"opaque","token":3}})
        );
        assert_eq!(identity.field_bytes(0), Err(IdentityError::Limit));
        assert_eq!(identity.field_bytes(1), Ok(1));
    }
}
