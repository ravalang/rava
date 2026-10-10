use super::InputError;
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, fmt, str::FromStr};

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version {
    core: [u32; 3],
    prerelease: Option<String>,
}
impl Version {
    pub fn parse(text: &str) -> Result<Self, InputError> {
        let (core, prerelease) = Self::validate(text)?;
        let prerelease = prerelease
            .map(|text| {
                let mut result = String::new();
                result
                    .try_reserve_exact(text.len())
                    .map_err(|_| InputError("cannot allocate version prerelease"))?;
                result.push_str(text);
                Ok(result)
            })
            .transpose()?;
        Ok(Self { core, prerelease })
    }
    pub(super) fn validate(text: &str) -> Result<([u32; 3], Option<&str>), InputError> {
        let invalid = || {
            InputError(
                "expected MAJOR.MINOR.PATCH with an optional prerelease, at most 96 ASCII bytes",
            )
        };
        if text.len() > 96 || !text.is_ascii() {
            return Err(invalid());
        }
        let (core, prerelease) = match text.split_once('-') {
            Some((core, pre)) => {
                if pre.is_empty()
                    || pre.len() > 64
                    || !pre.split('.').all(|part| {
                        !part.is_empty()
                            && part
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                            && (!part.bytes().all(|byte| byte.is_ascii_digit())
                                || part.len() == 1
                                || !part.starts_with('0'))
                    })
                {
                    return Err(invalid());
                }
                (core, Some(pre))
            }
            None => (text, None),
        };
        let mut parts = core.split('.');
        let mut numbers = [0; 3];
        for slot in &mut numbers {
            let part = parts.next().ok_or_else(invalid)?;
            if part.is_empty()
                || !part.bytes().all(|byte| byte.is_ascii_digit())
                || part.len() > 1 && part.starts_with('0')
            {
                return Err(invalid());
            }
            *slot = part.parse().map_err(|_| invalid())?;
        }
        if parts.next().is_some() {
            return Err(invalid());
        }
        Ok((numbers, prerelease))
    }
    pub fn is_stable(&self) -> bool {
        self.prerelease.is_none()
    }
    pub fn storage_bytes(&self) -> usize {
        self.prerelease.as_ref().map_or(0, String::capacity)
    }
}
impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => {
                    let mut aa = a.split('.');
                    let mut bb = b.split('.');
                    loop {
                        let order = match (aa.next(), bb.next()) {
                            (None, None) => return Ordering::Equal,
                            (None, Some(_)) => return Ordering::Less,
                            (Some(_), None) => return Ordering::Greater,
                            (Some(a), Some(b)) => match (
                                a.bytes().all(|b| b.is_ascii_digit()),
                                b.bytes().all(|b| b.is_ascii_digit()),
                            ) {
                                (true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
                                (true, false) => Ordering::Less,
                                (false, true) => Ordering::Greater,
                                (false, false) => a.cmp(b),
                            },
                        };
                        if order != Ordering::Equal {
                            return order;
                        }
                    }
                }
            })
    }
}
impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.core[0], self.core[1], self.core[2])?;
        if let Some(pre) = &self.prerelease {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}
impl FromStr for Version {
    type Err = InputError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}
impl TryFrom<String> for Version {
    type Error = InputError;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Self::parse(&s)
    }
}
impl From<Version> for String {
    fn from(v: Version) -> Self {
        v.to_string()
    }
}
