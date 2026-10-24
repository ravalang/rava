//! Pure service contracts and declarative adapter registry. No host/environment access.
pub mod configuration;
pub mod contracts;
pub mod evidence;
pub mod intelligence;
pub mod mail;
pub mod provider;
pub mod routes;
use configuration::ConfigError;
use num_rational::BigRational;
use num_traits::{One, Zero};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confidence(BigRational);
impl Confidence {
    pub fn contains(value: &BigRational) -> bool {
        value >= &BigRational::zero() && value <= &BigRational::one()
    }
    pub fn new(value: BigRational) -> Option<Self> {
        Self::contains(&value).then_some(Self(value))
    }
    pub fn value(&self) -> &BigRational {
        &self.0
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    InitializationReady,
    Executable,
}
impl Availability {
    pub fn name(self) -> &'static str {
        match self {
            Self::InitializationReady => "initialization-ready",
            Self::Executable => "executable",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct AdapterDescriptor {
    pub implementation: &'static str,
    pub version: &'static str,
    pub schema: &'static str,
    pub operation: &'static str,
    pub availability: Availability,
    pub idempotency_seconds: Option<u32>,
}
pub const ADAPTERS: &[AdapterDescriptor] = &[
    AdapterDescriptor {
        implementation: "openai-speech",
        version: "1.0.0",
        schema: "1",
        operation: "transcribe",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "openai-text",
        version: "1.0.0",
        schema: "1",
        operation: "summarize",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "resend-mail",
        version: "1.0.0",
        schema: "1",
        operation: "send",
        availability: Availability::Executable,
        idempotency_seconds: Some(86400),
    },
    AdapterDescriptor {
        implementation: "assemblyai-speech",
        version: "1.0.0",
        schema: "1",
        operation: "transcribe",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "deepgram-speech",
        version: "1.0.0",
        schema: "1",
        operation: "transcribe",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "xai-text",
        version: "1.0.0",
        schema: "1",
        operation: "summarize",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "anthropic-text",
        version: "1.0.0",
        schema: "1",
        operation: "summarize",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "gemini-text",
        version: "1.0.0",
        schema: "1",
        operation: "summarize",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "groq-text",
        version: "1.0.0",
        schema: "1",
        operation: "summarize",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "deepseek-text",
        version: "1.0.0",
        schema: "1",
        operation: "summarize",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "openai-decisions",
        version: "1.0.0",
        schema: "1",
        operation: "decide",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
    AdapterDescriptor {
        implementation: "smtp-mail",
        version: "1.0.0",
        schema: "1",
        operation: "send",
        availability: Availability::Executable,
        idempotency_seconds: None,
    },
];
pub fn descriptor(implementation: &str, version: &str) -> Option<&'static AdapterDescriptor> {
    ADAPTERS
        .iter()
        .find(|d| d.implementation == implementation && d.version == version)
}
#[derive(Clone, Debug)]
pub struct Configuration {
    pub descriptor: Option<&'static AdapterDescriptor>,
    pub fingerprint: String,
    pub canonical: Value,
}
fn bounded(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn language(s: &str, auto: bool) -> bool {
    (auto && s == "auto")
        || s != "auto" && (2..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase())
}
fn canonical(
    value: &Value,
    path: &mut Vec<String>,
    depth: usize,
    items: &mut usize,
) -> Result<Value, ConfigError> {
    *items += 1;
    if depth > 8 {
        return Err(ConfigError::bounds("config", 0, 8, Some(depth as u64)).with_path(path.clone()));
    }
    if *items > 256 {
        return Err(
            ConfigError::bounds("config", 1, 256, Some(*items as u64)).with_path(path.clone())
        );
    }
    Ok(match value {
        Value::Object(map) => {
            let mut sorted = serde_json::Map::new();
            for (key, value) in map {
                path.push(key.clone());
                let lower = key.to_ascii_lowercase();
                if ["secret", "token", "password", "credential", "api_key"]
                    .iter().any(|s| lower.contains(s)) && key != "maximum_output_tokens" {
                    return Err(ConfigError::secret(path));
                }
                if !bounded(key) {
                    return Err(ConfigError::constraint("config", "field-name", "Use a nonempty field name of at most 256 bytes, without controls or surrounding whitespace.").with_path(path.clone()));
                }
                sorted.insert(key.clone(), canonical(value, path, depth + 1, items)?);
                path.pop();
            }
            Value::Object(sorted)
        }
        Value::Array(values) => {
            let mut result = Vec::with_capacity(values.len().min(256));
            for (index, value) in values.iter().enumerate() {
                path.push(index.to_string());
                result.push(canonical(value, path, depth + 1, items)?);
                path.pop();
            }
            Value::Array(result)
        }
        Value::String(s) if s.len() <= 4096 && !s.chars().any(char::is_control) => value.clone(),
        Value::Bool(_) | Value::Number(_) => value.clone(),
        Value::String(s) if s.len() > 4096 => return Err(ConfigError::bounds("config", 0, 4096, Some(s.len() as u64)).with_path(path.clone())),
        _ => return Err(ConfigError::constraint("config", "configuration-value", "Use a table, list, number, Bool or a String of at most 4096 bytes without control characters.").with_path(path.clone())),
    })
}
pub fn configure(
    implementation: &str,
    version: &str,
    config: Option<&Value>,
    operations: &[&str],
) -> Result<Configuration, ConfigError> {
    let d = descriptor(implementation, version);
    let raw = config.cloned().unwrap_or_else(|| json!({}));
    let canonical = canonical(&raw, &mut vec!["config".into()], 0, &mut 0)?;
    let map = canonical
        .as_object()
        .ok_or_else(|| ConfigError::typed("config", Some(&canonical), "a table"))?;
    if d.is_none() && !map.is_empty() {
        return Err(ConfigError::constraint(
            "config",
            "unavailable-schema",
            "Use absent or empty configuration for an adapter whose schema is unavailable.",
        ));
    }
    if let Some(d) = d {
        if config.is_none() {
            return Err(ConfigError::missing(
                "config",
                "the fields required by the installed adapter",
            ));
        }
        if !operations.contains(&d.operation) {
            return Err(ConfigError::relationship(
                "config",
                &["grant", "operations", "implementation"],
                format!(
                    "The selected adapter requires `{}` in its grant operations.",
                    d.operation
                ),
            ));
        }
        let required: &[&str] = match implementation {
            "openai-speech" | "deepgram-speech" => {
                &["model", "language", "timestamps", "diarization"]
            }
            "assemblyai-speech" => &[
                "model",
                "language",
                "timestamps",
                "diarization",
                "poll_interval_milliseconds",
            ],
            "openai-text" | "anthropic-text" | "gemini-text" => &[
                "model",
                "language",
                "maximum_output_tokens",
                "summary_policy",
            ],
            "xai-text" | "groq-text" | "deepseek-text" => &[
                "model",
                "language",
                "maximum_output_tokens",
                "summary_policy",
                "output_mode",
            ],
            "resend-mail" => &["sender"],
            "openai-decisions" => &["model"],
            "smtp-mail" => &[
                "sender",
                "security",
                "authentication",
                "username",
                "ehlo_name",
            ],
            _ => {
                return Err(ConfigError::constraint(
                    "config",
                    "unavailable-schema",
                    "Select an installed adapter version with a configuration schema.",
                ));
            }
        };
        let optional: &[&str] = if matches!(implementation, "resend-mail" | "smtp-mail") {
            &["allowed_recipients"]
        } else if matches!(
            implementation,
            "openai-speech" | "openai-text" | "openai-decisions"
        ) {
            &[]
        } else {
            &["reported_models"]
        };
        for key in required {
            if !map.contains_key(*key) {
                return Err(ConfigError::missing(
                    &format!("config.{key}"),
                    "the required configuration value",
                ));
            }
        }
        for key in map.keys() {
            if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
                return Err(
                    ConfigError::unknown("config", &[required, optional].concat())
                        .with_path(vec!["config".into(), key.clone()]),
                );
            }
        }
        let string = |key: &str| {
            map[key]
                .as_str()
                .filter(|s| bounded(s))
                .ok_or_else(|| ConfigError::constraint(&format!("config.{key}"), "bounded-string", "Use a nonempty String of at most 256 bytes, without controls or surrounding whitespace."))
        };
        if let Some(aliases) = map.get("reported_models") {
            let values = aliases.as_array().ok_or_else(|| {
                ConfigError::typed("config.reported_models", Some(aliases), "a list")
            })?;
            let mut seen = std::collections::BTreeSet::new();
            if values.is_empty()
                || values.len() > 64
                || values.iter().any(|v| {
                    v.as_str().is_none_or(|s| {
                        !bounded(s) || s.chars().any(char::is_whitespace) || !seen.insert(s)
                    })
                })
            {
                return Err(ConfigError::constraint(
                    "config.reported_models",
                    "model-identities",
                    "List from 1 to 64 unique explicit model identities, each at most 256 bytes without whitespace or controls.",
                ));
            }
        }
        match implementation {
            "assemblyai-speech" | "deepgram-speech" => {
                let model = string("model")?;
                if model.chars().any(char::is_whitespace) {
                    return Err(ConfigError::constraint(
                        "config.model",
                        "model-identity",
                        "Use an explicit model identifier without whitespace.",
                    ));
                }
                let lang = string("language")?;
                if lang != "auto"
                    && (!rava_format::text::valid_language(lang) || lang != lang.to_lowercase())
                {
                    return Err(ConfigError::constraint(
                        "config.language",
                        "speech-language",
                        if implementation == "openai-speech" {
                            "Use `auto` or a lowercase language identifier of 2 to 8 ASCII letters."
                        } else {
                            "Use `auto` or a valid lowercase language tag."
                        },
                    ));
                }
                for key in ["timestamps", "diarization"] {
                    map[key].as_bool().ok_or_else(|| {
                        ConfigError::typed(&format!("config.{key}"), map.get(key), "Bool")
                    })?;
                }
                if implementation == "assemblyai-speech"
                    && map["poll_interval_milliseconds"]
                        .as_u64()
                        .is_none_or(|n| n == 0)
                {
                    return Err(ConfigError::bounds(
                        "config.poll_interval_milliseconds",
                        1,
                        u64::MAX,
                        map["poll_interval_milliseconds"].as_u64(),
                    ));
                }
            }
            "openai-speech" => {
                let model = string("model")?;
                let lang = string("language")?;
                if !language(lang, true) {
                    return Err(ConfigError::constraint(
                        "config.language",
                        "speech-language",
                        if implementation == "openai-speech" {
                            "Use `auto` or a lowercase language identifier of 2 to 8 ASCII letters."
                        } else {
                            "Use `auto` or a valid lowercase language tag."
                        },
                    ));
                }
                let timestamps = map["timestamps"].as_bool().ok_or_else(|| {
                    ConfigError::typed("config.timestamps", map.get("timestamps"), "Bool")
                })?;
                let diarization = map["diarization"].as_bool().ok_or_else(|| {
                    ConfigError::typed("config.diarization", map.get("diarization"), "Bool")
                })?;
                let valid = match model {
                    "whisper-1" => !diarization,
                    "gpt-4o-transcribe" | "gpt-4o-mini-transcribe" => !timestamps && !diarization,
                    "gpt-4o-transcribe-diarize" => timestamps && diarization && lang == "auto",
                    _ => {
                        return Err(ConfigError::choice(
                            "config.model",
                            &[
                                "whisper-1",
                                "gpt-4o-transcribe",
                                "gpt-4o-mini-transcribe",
                                "gpt-4o-transcribe-diarize",
                            ],
                        ));
                    }
                };
                if !valid {
                    return Err(ConfigError::relationship(
                        "config",
                        &["model", "timestamps", "diarization", "language"],
                        match model {
                            "whisper-1" => "`whisper-1` requires diarization to be false.",
                            "gpt-4o-transcribe-diarize" => {
                                "This model requires timestamps and diarization to be true, and language to be `auto`."
                            }
                            _ => "This model requires timestamps and diarization to be false.",
                        },
                    ));
                }
            }
            "openai-decisions" => {
                if string("model")?.chars().any(char::is_whitespace) {
                    return Err(ConfigError::constraint(
                        "config.model",
                        "model-identity",
                        "Use an explicit model identifier without whitespace, such as `gpt-6-luna`.",
                    ));
                }
            }
            "openai-text" | "xai-text" | "groq-text" | "deepseek-text" | "anthropic-text"
            | "gemini-text" => {
                if string("model")?.chars().any(char::is_whitespace) {
                    return Err(ConfigError::constraint(
                        "config.model",
                        "model-identity",
                        "Use an explicit model identifier without whitespace.",
                    ));
                }
                if !language(string("language")?, false) {
                    return Err(ConfigError::constraint(
                        "config.language",
                        "summary-language",
                        "Use a lowercase language identifier of 2 to 8 ASCII letters; `auto` is unavailable for summaries.",
                    ));
                }
                if !map["maximum_output_tokens"]
                    .as_u64()
                    .is_some_and(|n| (1..=100_000).contains(&n))
                {
                    return Err(ConfigError::bounds(
                        "config.maximum_output_tokens",
                        1,
                        100_000,
                        map["maximum_output_tokens"].as_u64(),
                    ));
                }
                if implementation == "gemini-text" && !routes::valid_segment(string("model")?) {
                    return Err(ConfigError::constraint(
                        "config.model",
                        "model-path-segment",
                        "Use one model identifier made of ASCII letters, digits, hyphens, underscores or dots.",
                    ));
                }
                if matches!(implementation, "xai-text" | "groq-text" | "deepseek-text") {
                    let mode = string("output_mode")?;
                    if !["json-schema", "json-object"].contains(&mode)
                        || implementation == "deepseek-text" && mode != "json-object"
                    {
                        return Err(ConfigError::choice(
                            "config.output_mode",
                            if implementation == "deepseek-text" {
                                &["json-object"]
                            } else {
                                &["json-schema", "json-object"]
                            },
                        ));
                    }
                }
                if !["complete", "allow-partial"].contains(&string("summary_policy")?) {
                    return Err(ConfigError::choice(
                        "config.summary_policy",
                        &["complete", "allow-partial"],
                    ));
                }
            }
            "resend-mail" | "smtp-mail" => {
                mail::recipient(string("sender")?).map_err(|_| ConfigError::constraint("config.sender", "mailbox", "Use one supported mailbox address, without a display name or control characters."))?;
                if let Some(allowed) = map.get("allowed_recipients") {
                    let list = allowed.as_array().ok_or_else(|| {
                        ConfigError::typed("config.allowed_recipients", Some(allowed), "a list")
                    })?;
                    let mut seen = std::collections::BTreeSet::new();
                    for value in list {
                        let r = mail::recipient(
                            value.as_str().ok_or_else(|| ConfigError::typed("config.allowed_recipients", Some(value), "String"))?,
                        )
                        .map_err(|_| ConfigError::constraint("config.allowed_recipients", "mailbox", "Use supported mailbox addresses without display names or control characters."))?;
                        if !seen.insert(r) {
                            return Err(ConfigError::duplicate("config.allowed_recipients"));
                        }
                    }
                }
                if implementation == "smtp-mail" {
                    if !["tls", "starttls"].contains(&string("security")?) {
                        return Err(ConfigError::choice("config.security", &["tls", "starttls"]));
                    }
                    let auth = string("authentication")?;
                    if !["plain", "login", "xoauth2", "oauthbearer", "none"].contains(&auth) {
                        return Err(ConfigError::choice(
                            "config.authentication",
                            &["plain", "login", "xoauth2", "oauthbearer", "none"],
                        ));
                    }
                    let user = map["username"].as_str().ok_or_else(|| {
                        ConfigError::typed("config.username", map.get("username"), "String")
                    })?;
                    if user.chars().any(char::is_control)
                        || user.len() > 256
                        || (auth == "none") != user.is_empty()
                    {
                        return Err(ConfigError::relationship(
                            "config.username",
                            &["username", "authentication"],
                            "Use at most 256 bytes without controls. The username must be empty exactly when authentication is `none`.",
                        ));
                    }
                    if !mail::domain(string("ehlo_name")?) {
                        return Err(ConfigError::constraint(
                            "config.ehlo_name",
                            "smtp-domain",
                            "Use a valid domain name for SMTP EHLO.",
                        ));
                    }
                }
            }
            _ => unreachable!(),
        }
    }
    let identity = json!({"implementation":implementation,"version":version,"schema":d.map(|d| d.schema),"config":canonical});
    let fingerprint = format!("{:x}", Sha256::digest(identity.to_string().as_bytes()));
    Ok(Configuration {
        descriptor: d,
        fingerprint,
        canonical,
    })
}
/// Validate independently supplied segment timing without requiring a provider.
pub fn valid_segment(start: i128, end: i128, duration: i128) -> bool {
    start >= 0 && start <= end && end <= duration
}
/// Bounded provenance identifiers suitable for structured diagnostic metadata.
pub fn valid_identifier(value: &str) -> bool {
    bounded(value)
}
