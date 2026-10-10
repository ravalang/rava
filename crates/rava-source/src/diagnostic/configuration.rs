//! Configuration evidence is retained where a value is decoded or constrained.
use super::{Explanation, FactValue, Reason};
use crate::Diagnostic;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Environment,
    RuntimeSetting,
}
impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::RuntimeSetting => "runtime setting",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Number {
        minimum: u64,
        maximum: u64,
        observed: Option<u64>,
    },
    Encoding,
    Choice {
        accepted: Vec<String>,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigurationError {
    pub name: String,
    pub origin: Origin,
    pub problem: Problem,
    pub default: Option<u64>,
}
impl ConfigurationError {
    pub fn number(
        name: &str,
        origin: Origin,
        observed: Option<u64>,
        minimum: u64,
        maximum: u64,
    ) -> Self {
        Self {
            name: name.into(),
            origin,
            problem: Problem::Number {
                minimum,
                maximum,
                observed,
            },
            default: None,
        }
    }
    pub fn choice(name: &str, accepted: &[&str]) -> Self {
        Self {
            name: name.into(),
            origin: Origin::Environment,
            problem: Problem::Choice {
                accepted: accepted.iter().map(|s| (*s).into()).collect(),
            },
            default: None,
        }
    }
    pub fn with_default(mut self, default: u64) -> Self {
        self.default = Some(default);
        self
    }
    pub fn diagnostic(&self, code: &'static str) -> Diagnostic {
        let (reason, requirement) = match &self.problem {
            Problem::Number {
                minimum, maximum, ..
            } => (
                Reason::ConfigurationNumber,
                match (*minimum, *maximum) {
                    (1, u64::MAX) => "a positive integer".into(),
                    (0, u64::MAX) => "an unsigned integer".into(),
                    (_, u64::MAX) => format!("an integer of at least {minimum}"),
                    _ => format!("an integer from {minimum} to {maximum}"),
                },
            ),
            Problem::Encoding => (Reason::ConfigurationEncoding, "UTF-8 digits".into()),
            Problem::Choice { accepted } => (
                Reason::ConfigurationChoice,
                accepted
                    .iter()
                    .map(|v| format!("`{v}`"))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        };
        let mut e = Explanation::new(reason);
        e.fact(
            FactValue::Name {
                spelling: self.name.clone(),
                namespace: self.origin.name().into(),
            },
            None,
        );
        e.fact(
            FactValue::Requirement {
                rule: "R072".into(),
                detail: requirement.clone(),
            },
            None,
        );
        match &self.problem {
            Problem::Number {
                minimum,
                maximum,
                observed,
            } => {
                e.fact(
                    FactValue::Bounds {
                        domain: self.name.clone(),
                        minimum: Some(minimum.to_string()),
                        maximum: Some(maximum.to_string()),
                        observed: observed
                            .map_or_else(|| "not an unsigned integer".into(), |n| n.to_string()),
                    },
                    None,
                );
            }
            Problem::Encoding => {
                e.fact(
                    FactValue::Syntax {
                        expected: vec!["UTF-8 digits".into()],
                        found: "non-UTF-8 bytes".into(),
                    },
                    None,
                );
            }
            Problem::Choice { accepted } => {
                e.fact(
                    FactValue::Alternatives {
                        namespace: "configuration value".into(),
                        owner: Some(self.name.clone()),
                        names: accepted.clone(),
                    },
                    None,
                );
            }
        }
        let mut d =
            Diagnostic::error(code, format!("`{}` needs {requirement}.", self.name)).explained(e);
        d.rule = Some("R072");
        if let Problem::Number {
            observed: Some(value),
            ..
        } = self.problem
        {
            d.notes.push(format!("The configured value is {value}."));
        }
        d.notes.push(match (self.origin, self.default) {
            (Origin::Environment, Some(default)) => format!(
                "Set `{}` within this range, or unset it to use the default of {default}.",
                self.name
            ),
            (Origin::Environment, None) => format!(
                "Update the `{}` environment variable before running the program.",
                self.name
            ),
            (Origin::RuntimeSetting, _) => format!(
                "Update `{}` in the runtime configuration before starting this operation.",
                self.name
            ),
        });
        d
    }
}
impl std::fmt::Display for ConfigurationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.diagnostic("E_CONFIG").message.fmt(f)
    }
}
impl std::error::Error for ConfigurationError {}

/// Parse an immutable environment value. Reading process state belongs to the
/// launcher; library code supplies an explicit lookup instead.
pub fn positive_value(
    name: &str,
    value: Option<&std::ffi::OsStr>,
    default: u64,
) -> Result<u64, ConfigurationError> {
    let Some(value) = value else {
        return Ok(default);
    };
    let text = value.to_str().ok_or_else(|| ConfigurationError {
        name: name.into(),
        origin: Origin::Environment,
        problem: Problem::Encoding,
        default: Some(default),
    })?;
    let n = text.parse::<u64>().ok();
    n.filter(|n| *n > 0).ok_or_else(|| {
        ConfigurationError::number(name, Origin::Environment, n, 1, u64::MAX).with_default(default)
    })
}
pub fn positive(name: &str, default: u64) -> Result<u64, ConfigurationError> {
    positive_value(name, std::env::var_os(name).as_deref(), default)
}
pub fn bounded(
    name: &str,
    value: u64,
    minimum: u64,
    maximum: u64,
    origin: Origin,
) -> Result<u64, ConfigurationError> {
    if value < minimum || value > maximum {
        Err(ConfigurationError::number(
            name,
            origin,
            Some(value),
            minimum,
            maximum,
        ))
    } else {
        Ok(value)
    }
}
pub fn size_value(name: &str, value: u64, origin: Origin) -> Result<usize, ConfigurationError> {
    usize::try_from(value)
        .map_err(|_| ConfigurationError::number(name, origin, Some(value), 0, usize::MAX as u64))
}
pub fn size(name: &str, default: usize) -> Result<usize, ConfigurationError> {
    size_value(name, positive(name, default as u64)?, Origin::Environment)
        .map_err(|e| e.with_default(default as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn environment_numbers_keep_origin_default_and_observed_bounds() {
        assert_eq!(positive_value("RAVA_MAX_VALUES", None, 24).unwrap(), 24);
        assert_eq!(
            positive_value("RAVA_MAX_VALUES", Some("32".as_ref()), 24).unwrap(),
            32
        );
        for (text, observed) in [
            ("0", Some(0)),
            ("-1", None),
            ("18446744073709551616", None),
            ("abc", None),
        ] {
            let error = positive_value("RAVA_MAX_VALUES", Some(text.as_ref()), 24).unwrap_err();
            assert_eq!(error.origin, Origin::Environment);
            assert_eq!(
                error.problem,
                Problem::Number {
                    minimum: 1,
                    maximum: u64::MAX,
                    observed
                }
            );
            let d = error.diagnostic("E_CONFIG");
            d.explanation.as_ref().unwrap().validate().unwrap();
            assert!(d.notes.iter().any(|n| n.contains("default of 24")));
            assert!(d.labels.is_empty());
        }
    }
    #[cfg(unix)]
    #[test]
    fn non_utf8_configuration_has_its_own_reason() {
        use std::os::unix::ffi::OsStrExt;
        let e = positive_value(
            "RAVA_MAX_BITS",
            Some(std::ffi::OsStr::from_bytes(&[0xff])),
            64,
        )
        .unwrap_err();
        assert_eq!(
            e.diagnostic("E_CONFIG").explanation.unwrap().reason,
            Reason::ConfigurationEncoding
        );
    }
    #[test]
    fn representation_and_choices_keep_the_actual_contract() {
        let error = bounded(
            "RAVA_MAX_AUDIO_CHANNELS",
            65536,
            0,
            u16::MAX as u64,
            Origin::Environment,
        )
        .unwrap_err();
        assert_eq!(
            error.problem,
            Problem::Number {
                minimum: 0,
                maximum: 65535,
                observed: Some(65536)
            }
        );
        let choices = ConfigurationError::choice("RAVA_DIAGNOSTICS_FORMAT", &["human", "json"])
            .diagnostic("E_CONFIG");
        choices.explanation.as_ref().unwrap().validate().unwrap();
        assert!(choices.message.contains("`human`, `json`"));
    }
}
