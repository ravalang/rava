//! Declarative provider requests shared by package checking and host launch.
use crate::configuration::ConfigError;
use serde_json::Value;
use std::collections::BTreeSet;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceKind {
    Speech,
    Text,
    Mail,
    Decision,
}
impl ServiceKind {
    pub fn operation(self) -> &'static str {
        match self {
            Self::Speech => "transcribe",
            Self::Text => "summarize",
            Self::Mail => "send",
            Self::Decision => "decide",
        }
    }
    pub fn route(self) -> &'static str {
        match self {
            Self::Speech => "/v1/audio/transcriptions",
            Self::Text => "/v1/responses",
            Self::Mail => "/emails",
            Self::Decision => "/v1/decisions",
        }
    }
    pub fn source(self) -> &'static str {
        match self {
            Self::Speech => "SpeechProvider",
            Self::Text => "TextProvider",
            Self::Mail => "MailProvider",
            Self::Decision => "DecisionProvider",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterBinding {
    pub name: String,
    pub implementation: String,
    pub version: String,
    pub config: Option<Value>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderRequest {
    pub operations: Vec<String>,
    pub origins: Vec<String>,
    pub credential_env: String,
    pub maximum_bytes: usize,
    pub timeout_nanoseconds: u64,
    pub adapter: Option<AdapterBinding>,
}
pub fn origin(text: &str) -> Result<String, ConfigError> {
    if text.contains('\\') || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ConfigError::constraint(
            "endpoints",
            "origin-characters",
            "Use an endpoint without whitespace, controls or backslashes.",
        ));
    }
    let u = Url::parse(text).map_err(|_| {
        ConfigError::constraint(
            "endpoints",
            "origin-syntax",
            "Use an absolute HTTPS origin, or an SMTP endpoint with an explicit port.",
        )
    })?;
    if matches!(u.scheme(), "smtp" | "smtps") {
        if !u.username().is_empty()
            || u.password().is_some()
            || !matches!(u.path(), "" | "/")
            || u.query().is_some()
            || u.fragment().is_some()
            || u.port().is_none_or(|p| p == 0)
        {
            return Err(ConfigError::constraint(
                "endpoints",
                "smtp-origin",
                "Use smtp://host:port or smtps://host:port, without credentials, a path, query or fragment.",
            ));
        }
        let host = u
            .host_str()
            .ok_or_else(|| ConfigError::missing("endpoints", "an SMTP host"))?;
        let host = url::Host::parse(host).map_err(|_| {
            ConfigError::constraint(
                "endpoints",
                "smtp-host",
                "Use a valid domain name or IP address.",
            )
        })?;
        if let url::Host::Domain(name) = &host
            && !crate::mail::domain(name)
        {
            return Err(ConfigError::constraint(
                "endpoints",
                "smtp-host",
                "Use a valid domain name or IP address.",
            ));
        }
        return Ok(format!(
            "{}://{}:{}",
            u.scheme(),
            host,
            u.port().ok_or_else(|| ConfigError::missing(
                "endpoints",
                "an explicit positive SMTP port"
            ))?
        ));
    }

    if u.scheme() != "https"
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.path() != "/"
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err(ConfigError::constraint(
            "endpoints",
            "https-origin",
            "Use https://host with an optional port and no credentials, non-root path, query or fragment.",
        ));
    }
    Ok(u.origin().ascii_serialization())
}
impl ProviderRequest {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.maximum_bytes == 0 {
            return Err(ConfigError::bounds(
                "maximum_bytes",
                1,
                usize::MAX as u64,
                Some(0),
            ));
        }
        if self.timeout_nanoseconds == 0 {
            return Err(ConfigError::bounds(
                "timeout_nanoseconds",
                1,
                u64::MAX,
                Some(0),
            ));
        }
        if self.credential_env.is_empty()
            || !self
                .credential_env
                .bytes()
                .enumerate()
                .all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || i > 0 && b.is_ascii_digit())
        {
            return Err(ConfigError::constraint(
                "credential_env",
                "credential-reference",
                "Name an environment variable using ASCII letters, underscores and digits; the first character cannot be a digit.",
            ));
        }
        if self.operations.is_empty() {
            return Err(ConfigError::missing("operations", "at least one operation"));
        }
        let mut seen = BTreeSet::new();
        for (i, operation) in self.operations.iter().enumerate() {
            let path = format!("operations.{i}");
            if !["transcribe", "summarize", "send", "decide"].contains(&operation.as_str()) {
                return Err(ConfigError::choice(
                    &path,
                    &["transcribe", "summarize", "send", "decide"],
                ));
            }
            if !seen.insert(operation) {
                return Err(ConfigError::duplicate(&path));
            }
        }
        let smtp = self
            .adapter
            .as_ref()
            .is_some_and(|a| a.implementation == "smtp-mail");
        if smtp && (self.origins.len() != 1 || self.operations.as_slice() != ["send"]) {
            return Err(ConfigError::relationship(
                "endpoints",
                &["endpoints", "operations"],
                "An SMTP grant needs exactly one endpoint and only the `send` operation.",
            ));
        }
        if self.origins.is_empty() {
            return Err(ConfigError::missing("endpoints", "at least one origin"));
        }
        let mut seen = BTreeSet::new();
        for (index, value) in self.origins.iter().enumerate() {
            let path = vec!["endpoints".into(), index.to_string()];
            let normalized = origin(value).map_err(|e| e.with_path(path.clone()))?;
            if smtp {
                let security = self
                    .adapter
                    .as_ref()
                    .and_then(|a| a.config.as_ref())
                    .and_then(|c| c.get("security"))
                    .and_then(Value::as_str);
                if !matches!(
                    (security, normalized.split(':').next()),
                    (Some("tls"), Some("smtps")) | (Some("starttls"), Some("smtp"))
                ) {
                    return Err(ConfigError::relationship(
                        "endpoints",
                        &["endpoints", "config.security"],
                        "Pair `tls` with `smtps://` or `starttls` with `smtp://`.",
                    )
                    .with_path(path));
                }
            } else if !normalized.starts_with("https://") {
                return Err(ConfigError::constraint(
                    "endpoints",
                    "adapter-https",
                    "This adapter requires an HTTPS origin.",
                )
                .with_path(path));
            }
            if !seen.insert(normalized) {
                return Err(ConfigError::duplicate("endpoints").with_path(path));
            }
        }
        if let Some(a) = &self.adapter {
            let prefix = vec!["adapters".into(), a.name.clone()];
            for (key, value) in [
                ("name", &a.name),
                ("implementation", &a.implementation),
                ("version", &a.version),
            ] {
                if !crate::valid_identifier(value) {
                    return Err(ConfigError::constraint(key, "adapter-identity", "Use a nonempty adapter identity of at most 256 bytes without controls or surrounding whitespace.").at(&prefix));
                }
            }
            if a.version == "latest" || a.version.contains(['*', '^', '~', '>', '<']) {
                return Err(ConfigError::constraint("version", "pinned-version", "Pin one exact adapter version; `latest`, wildcards and version ranges are unavailable.").at(&prefix));
            }
            crate::configure(
                &a.implementation,
                &a.version,
                a.config.as_ref(),
                &self
                    .operations
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            )
            .map_err(|e| e.at(&prefix))?;
        }
        Ok(())
    }
    /// Pure inspection: credentials and addresses remain declarative references.
    pub fn from_manifest(doc: &Value, name: &str) -> Result<Self, ConfigError> {
        let prefix = vec!["grants".into(), name.into()];
        let grant = doc
            .get("grants")
            .and_then(|g| g.get(name))
            .and_then(Value::as_object)
            .ok_or_else(|| {
                ConfigError::missing("grants", "a provider grant table").with_path(prefix.clone())
            })?;
        let allowed = [
            "kind",
            "operations",
            "endpoints",
            "credential_env",
            "maximum_bytes",
            "timeout_nanoseconds",
        ];
        for key in allowed {
            if !grant.contains_key(key) {
                return Err(ConfigError::missing(key, "a provider grant field").at(&prefix));
            }
        }
        if let Some(key) = grant.keys().find(|k| !allowed.contains(&k.as_str())) {
            return Err(ConfigError::unknown("", &allowed)
                .with_path(vec![key.clone()])
                .at(&prefix));
        }
        if grant["kind"].as_str() != Some("provider") {
            return Err(ConfigError::choice("kind", &["provider"]).at(&prefix));
        }
        let strings = |key: &str| -> Result<Vec<String>, ConfigError> {
            grant[key]
                .as_array()
                .ok_or_else(|| ConfigError::typed(key, grant.get(key), "a list").at(&prefix))?
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    v.as_str().map(str::to_owned).ok_or_else(|| {
                        ConfigError::typed(&format!("{key}.{i}"), Some(v), "String").at(&prefix)
                    })
                })
                .collect()
        };
        let mut adapter = None;
        if let Some(adapters) = doc.get("adapters") {
            for (binding, value) in adapters
                .as_object()
                .ok_or_else(|| ConfigError::typed("adapters", Some(adapters), "a table"))?
            {
                let ap = vec!["adapters".into(), binding.clone()];
                let a = value.as_object().ok_or_else(|| {
                    ConfigError::typed("adapters", Some(value), "a table").with_path(ap.clone())
                })?;
                if a.get("grant").and_then(Value::as_str) != Some(name) {
                    continue;
                }
                if adapter.is_some() {
                    return Err(ConfigError::relationship(
                        "grant",
                        &["grant"],
                        "Bind a provider grant to one adapter configuration.",
                    )
                    .at(&ap));
                }
                let allowed = ["implementation", "version", "grant", "config"];
                if let Some(key) = a.keys().find(|k| !allowed.contains(&k.as_str())) {
                    return Err(ConfigError::unknown("", &allowed)
                        .with_path(vec![key.clone()])
                        .at(&ap));
                }
                let s = |key: &str| {
                    a.get(key)
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| ConfigError::typed(key, a.get(key), "String").at(&ap))
                };
                adapter = Some(AdapterBinding {
                    name: binding.clone(),
                    implementation: s("implementation")?,
                    version: s("version")?,
                    config: a.get("config").cloned(),
                });
            }
        }
        let request = Self {
            operations: strings("operations")?,
            origins: strings("endpoints")?
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    origin(s).map_err(|e| {
                        e.with_path(vec!["endpoints".into(), i.to_string()])
                            .at(&prefix)
                    })
                })
                .collect::<Result<_, _>>()?,
            credential_env: grant["credential_env"]
                .as_str()
                .ok_or_else(|| {
                    ConfigError::typed("credential_env", grant.get("credential_env"), "String")
                        .at(&prefix)
                })?
                .to_owned(),
            maximum_bytes: grant["maximum_bytes"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| {
                    ConfigError::bounds(
                        "maximum_bytes",
                        1,
                        usize::MAX as u64,
                        grant["maximum_bytes"].as_u64(),
                    )
                    .at(&prefix)
                })?,
            timeout_nanoseconds: grant["timeout_nanoseconds"].as_u64().ok_or_else(|| {
                ConfigError::bounds(
                    "timeout_nanoseconds",
                    1,
                    u64::MAX,
                    grant["timeout_nanoseconds"].as_u64(),
                )
                .at(&prefix)
            })?,
            adapter,
        };
        request.validate().map_err(|e| {
            if e.path.first().is_some_and(|p| p == "adapters") {
                e
            } else {
                e.at(&prefix)
            }
        })?;
        Ok(request)
    }
}
