use super::{InputError, Version};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Requirement(RequirementKind);
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
enum RequirementKind {
    Exact(Version),
    Range { lower: Version, upper: Version },
}
impl Requirement {
    pub fn parse(s: &str) -> Result<Self, InputError> {
        if s.len() > 195 {
            return Err(InputError("version requirement exceeds 195 bytes"));
        }
        if let Some(rest) = s.strip_prefix(">=") {
            let (low, high) = rest.split_once(" <").ok_or(InputError(
                "expected >=VERSION <VERSION with one space and stable endpoints",
            ))?;
            let lower = Version::parse(low)?;
            let upper = Version::parse(high)?;
            if !lower.is_stable() || !upper.is_stable() || lower >= upper {
                return Err(InputError(
                    "version range requires increasing stable endpoints",
                ));
            }
            Ok(Self(RequirementKind::Range { lower, upper }))
        } else {
            Ok(Self(RequirementKind::Exact(Version::parse(s)?)))
        }
    }
    pub fn matches(&self, candidate: &Version) -> bool {
        match &self.0 {
            RequirementKind::Exact(v) => v == candidate,
            RequirementKind::Range { lower, upper } => {
                candidate.is_stable() && lower <= candidate && candidate < upper
            }
        }
    }
    pub fn is_exact(&self) -> bool {
        matches!(self.0, RequirementKind::Exact(_))
    }
}
impl fmt::Display for Requirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            RequirementKind::Exact(v) => v.fmt(f),
            RequirementKind::Range { lower, upper } => write!(f, ">={lower} <{upper}"),
        }
    }
}
impl FromStr for Requirement {
    type Err = InputError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}
impl TryFrom<String> for Requirement {
    type Error = InputError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::parse(&s)
    }
}
impl From<Requirement> for String {
    fn from(v: Requirement) -> Self {
        v.to_string()
    }
}
