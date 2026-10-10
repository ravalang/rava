use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InputError(pub &'static str);
impl InputError {
    /// Whether the shared decoder exhausted its byte or allocation allowance.
    pub fn is_limit(&self) -> bool {
        self.0.contains("exceed") || self.0.contains("allocate") || self.0.contains("allowance")
    }
}
impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for InputError {}

macro_rules! checked_string {
    ($name:ident, $check:expr, $message:literal) => {
        #[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);
        impl $name {
            pub fn parse(text: &str) -> Result<Self, InputError> {
                if ($check)(text) {
                    Ok(Self(text.to_owned()))
                } else {
                    Err(InputError($message))
                }
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
            /// Allocated UTF-8 storage retained by this checked value.
            pub fn storage_bytes(&self) -> usize {
                self.0.capacity()
            }
        }
        impl FromStr for $name {
            type Err = InputError;
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Self::parse(text)
            }
        }
        impl TryFrom<String> for $name {
            type Error = InputError;
            fn try_from(text: String) -> Result<Self, Self::Error> {
                if ($check)(&text) {
                    Ok(Self(text))
                } else {
                    Err(InputError($message))
                }
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}
fn hex(text: &str, prefix: &str, length: usize) -> bool {
    text.strip_prefix(prefix).is_some_and(|body| {
        body.len() == length
            && body
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
checked_string!(
    Digest,
    |s: &str| hex(s, "", 64),
    "expected 64 lowercase SHA-256 hexadecimal characters"
);
checked_string!(
    SourceId,
    |s: &str| hex(s, "source:", 32),
    "expected source: followed by 32 lowercase hexadecimal characters"
);
checked_string!(
    PackageKey,
    |s: &str| hex(s, "package:", 32),
    "expected package: followed by 32 lowercase hexadecimal characters"
);
checked_string!(
    PrincipalKey,
    |s: &str| hex(s, "publisher:", 32),
    "expected publisher: followed by 32 lowercase hexadecimal characters"
);
checked_string!(
    PackageName,
    package_name,
    "expected a lowercase package name of 1–64 ASCII bytes, with single hyphens between alphanumeric groups"
);
checked_string!(
    Alias,
    alias,
    "expected a capitalized ASCII dependency alias of 1–64 bytes other than Core"
);
pub(super) fn package_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}
fn alias(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s != "Core"
        && s.as_bytes()[0].is_ascii_uppercase()
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageId {
    pub source_id: SourceId,
    pub package_key: PackageKey,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseId {
    pub package: PackageId,
    pub version: super::Version,
    pub content_digest: Digest,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publisher {
    pub source_id: SourceId,
    pub principal_key: PrincipalKey,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Publication {
    pub release: ReleaseId,
    pub publisher: Publisher,
    pub authorization_digest: Digest,
    pub published_at: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticContext {
    pub language_profile: String,
    pub standard_bundle_digest: Option<Digest>,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceDependency {
    pub alias: Alias,
    pub instance: Digest,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Instance {
    Published {
        release: ReleaseId,
        semantic_context: SemanticContext,
        dependencies: Vec<InstanceDependency>,
    },
    Local {
        local_content_digest: Digest,
        semantic_context: SemanticContext,
        dependencies: Vec<InstanceDependency>,
    },
}
impl Instance {
    pub fn semantic_context(&self) -> &SemanticContext {
        match self {
            Self::Local {
                semantic_context, ..
            }
            | Self::Published {
                semantic_context, ..
            } => semantic_context,
        }
    }
    pub fn dependencies(&self) -> &[InstanceDependency] {
        match self {
            Self::Local { dependencies, .. } | Self::Published { dependencies, .. } => dependencies,
        }
    }
    /// Hash borrowed records; caller dependency order is normalized as before.
    pub fn digest(&self) -> Result<Digest, InputError> {
        let hex = super::encoding::instance_hash(self)?;
        let mut value = String::new();
        value
            .try_reserve_exact(64)
            .map_err(|_| InputError("cannot allocate instance digest"))?;
        value.push_str(std::str::from_utf8(&hex).expect("SHA-256 hexadecimal is ASCII"));
        Digest::try_from(value)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModuleOwner {
    Published { instance: Digest },
    Local { instance: Digest },
    Standard { bundle_digest: Digest },
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleId {
    pub owner: ModuleOwner,
    pub domain: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NominalId {
    pub module: ModuleId,
    pub declaration: Vec<String>,
}
