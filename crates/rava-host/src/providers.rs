//! Host-owned provider snapshots and local initialization.
use crate::HostError;
use crate::transport::{Cancellation, Executor, TransportPolicy};
use crate::{Grant, Host, Kind};
use rava_services::provider::ProviderRequest;
pub use rava_services::{contracts::InitializationIssue, provider::ServiceKind};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex, OnceLock},
};
use zeroize::Zeroizing;

pub struct Secret(Zeroizing<String>);
impl Secret {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }
    fn valid_smtp(&self, maximum: usize) -> bool {
        self.0.len() <= maximum && !self.0.chars().any(char::is_control)
    }
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
    fn valid(&self, maximum: usize) -> bool {
        self.0.len() <= maximum && self.0.bytes().all(|b| (0x21..=0x7e).contains(&b))
    }
    fn empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn authorization(
        &self,
        authentication: rava_services::routes::Authentication,
    ) -> Result<reqwest::header::HeaderValue, ()> {
        let value = Zeroizing::new(format!("{}{}", authentication.prefix(), self.0.as_str()));
        let mut header = reqwest::header::HeaderValue::from_str(&value).map_err(|_| ())?;
        header.set_sensitive(true);
        Ok(header)
    }
}
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialIssue {
    InvalidEncoding,
    Unavailable,
}
pub trait CredentialResolver: Send + Sync {
    fn resolve(&self, reference: &str) -> Result<Option<Secret>, CredentialIssue>;
}
#[derive(Debug)]
struct EnvironmentCredentials;
impl CredentialResolver for EnvironmentCredentials {
    fn resolve(&self, reference: &str) -> Result<Option<Secret>, CredentialIssue> {
        match std::env::var(reference) {
            Ok(s) => Ok(Some(Secret::new(s))),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(_) => Err(CredentialIssue::InvalidEncoding),
        }
    }
}
#[derive(Debug)]
struct EmptyCredentials;
impl CredentialResolver for EmptyCredentials {
    fn resolve(&self, _: &str) -> Result<Option<Secret>, CredentialIssue> {
        Ok(None)
    }
}
pub(crate) struct ProviderState {
    pub request: ProviderRequest,
    pub secret: Mutex<Result<Option<Secret>, CredentialIssue>>,
    pub revoked: Cancellation,
    /// A launch policy's call total, spent once per dispatched call.
    pub calls: std::sync::OnceLock<crate::ledger::Ledgers>,
}
impl fmt::Debug for ProviderState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderState")
            .field("adapter", &self.request.adapter.as_ref().map(|a| &a.name))
            .field("revoked", &self.revoked.is_cancelled())
            .finish_non_exhaustive()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderHandle {
    pub(crate) grant: Grant,
    pub(crate) kind: ServiceKind,
}
impl ProviderHandle {
    pub fn kind(self) -> ServiceKind {
        self.kind
    }
}
/// Explicit host-side revocation authority; Rava provider values cannot obtain it.
#[derive(Clone, Debug)]
pub struct ProviderRevoker(Arc<ProviderState>);
impl ProviderRevoker {
    pub fn revoke(&self) {
        self.0.revoked.cancel();
        if let Ok(mut secret) = self.0.secret.lock() {
            *secret = Ok(None);
        }
    }
}
pub(crate) struct Providers {
    pub states: BTreeMap<usize, Arc<ProviderState>>,
    resolver: Arc<dyn CredentialResolver>,
    pub policy: Arc<TransportPolicy>,
    pub executor: Arc<OnceLock<Result<Executor, ()>>>,
    owner: bool,
    pub active: Arc<std::sync::atomic::AtomicUsize>,
}
impl fmt::Debug for Providers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Providers")
            .field("grants", &self.states.len())
            .field("executor_started", &self.executor.get().is_some())
            .finish_non_exhaustive()
    }
}
impl Providers {
    pub(crate) fn fork(&self) -> Self {
        Self {
            states: self.states.clone(),
            resolver: self.resolver.clone(),
            policy: self.policy.clone(),
            executor: self.executor.clone(),
            active: self.active.clone(),
            owner: false,
        }
    }
    pub fn new(memory: bool) -> Self {
        Self {
            states: BTreeMap::new(),
            resolver: if memory {
                Arc::new(EmptyCredentials)
            } else {
                Arc::new(EnvironmentCredentials)
            },
            policy: Arc::new(TransportPolicy::default()),
            executor: Arc::new(OnceLock::new()),
            owner: true,
            active: Arc::default(),
        }
    }
    pub fn prepare(&self, mut request: ProviderRequest) -> Result<Arc<ProviderState>, HostError> {
        request.validate()?;
        request.origins = request
            .origins
            .iter()
            .map(|v| rava_services::provider::origin(v))
            .collect::<Result<_, _>>()?;
        let installed = request
            .adapter
            .as_ref()
            .and_then(|a| rava_services::descriptor(&a.implementation, &a.version))
            .is_some();
        let smtp = request
            .adapter
            .as_ref()
            .is_some_and(|a| a.implementation == "smtp-mail");
        let unauthenticated = smtp
            && request
                .adapter
                .as_ref()
                .and_then(|a| a.config.as_ref())
                .and_then(|c| c.get("authentication"))
                .and_then(serde_json::Value::as_str)
                == Some("none");
        let secret = if installed && !unauthenticated {
            self.resolver.resolve(&request.credential_env)
        } else {
            Ok(None)
        };
        let secret = secret.and_then(|s| match s {
            Some(s) if s.empty() => Ok(None),
            Some(s)
                if !(if smtp {
                    s.valid_smtp(self.policy.maximum_credential_bytes)
                } else {
                    s.valid(self.policy.maximum_credential_bytes)
                }) =>
            {
                Err(CredentialIssue::InvalidEncoding)
            }
            other => Ok(other),
        });
        Ok(Arc::new(ProviderState {
            request,
            secret: Mutex::new(secret),
            revoked: Cancellation::default(),
            calls: std::sync::OnceLock::new(),
        }))
    }
}
impl Drop for Providers {
    fn drop(&mut self) {
        if !self.owner {
            return;
        }
        for state in self.states.values() {
            ProviderRevoker(state.clone()).revoke();
        }
    }
}
impl Host {
    /// Select the embedding host's resolver before any provider grant is installed.
    pub fn set_credential_resolver(
        &mut self,
        resolver: Arc<dyn CredentialResolver>,
    ) -> Result<(), HostError> {
        if !self.providers.states.is_empty() {
            return Err(HostError::state(
                "set credential resolver",
                "provider credentials are already bound",
                "Select the resolver before installing provider grants.",
            ));
        }
        self.providers.resolver = resolver;
        Ok(())
    }
    pub fn set_transport_policy(&mut self, policy: TransportPolicy) -> Result<(), HostError> {
        if !self.providers.states.is_empty() || self.providers.executor.get().is_some() {
            return Err(HostError::state(
                "set transport policy",
                "provider policy is already bound",
                "Select transport policy before installing grants or starting the executor.",
            ));
        }
        policy.validate()?;
        self.providers.policy = Arc::new(policy);
        Ok(())
    }
    /// Sets a provider grant's call total, once, as its launch policy states it.
    pub(crate) fn limit_provider_calls(&self, grant: Grant, calls: u64) -> Result<(), HostError> {
        self.entry(grant, Kind::ProviderGrant)?;
        let state = self.providers.states.get(&grant.index).ok_or_else(|| {
            HostError::internal("limit provider calls", "The provider grant has no state.")
        })?;
        let ledgers = crate::ledger::Ledgers::default()
            .with_total(calls, None)
            .expect("a first total");
        state.calls.set(ledgers).map_err(|_| {
            HostError::internal("limit provider calls", "The call total is already set.")
        })
    }
    pub fn provider_revoker(&self, grant: Grant) -> Result<ProviderRevoker, HostError> {
        self.validate(grant, Kind::ProviderGrant)?;
        Ok(ProviderRevoker(
            self.providers
                .states
                .get(&grant.index)
                .ok_or_else(|| {
                    HostError::internal(
                        "revoke provider",
                        "The validated provider has no host state.",
                    )
                })?
                .clone(),
        ))
    }
    pub fn configure_provider(
        &self,
        grant: Grant,
        kind: ServiceKind,
    ) -> Result<ProviderHandle, InitializationIssue> {
        use InitializationIssue::*;
        self.validate(grant, Kind::ProviderGrant)
            .map_err(|_| Denied)?;
        let state = self.providers.states.get(&grant.index).ok_or(Denied)?;
        let binding = state.request.adapter.as_ref().ok_or(AdapterUnavailable)?;
        if !rava_services::ADAPTERS
            .iter()
            .any(|d| d.implementation == binding.implementation)
        {
            return Err(AdapterUnavailable);
        }
        let descriptor = rava_services::descriptor(&binding.implementation, &binding.version)
            .ok_or(IncompatibleVersion)?;
        if descriptor.operation != kind.operation()
            || !state
                .request
                .operations
                .iter()
                .any(|o| o == kind.operation())
        {
            return Err(UnsupportedFeature);
        }
        rava_services::configure(
            &binding.implementation,
            &binding.version,
            binding.config.as_ref(),
            &state
                .request
                .operations
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        )
        .map_err(|_| InvalidConfiguration)?;
        if state.revoked.is_cancelled() {
            return Err(Denied);
        }
        if binding.implementation == "smtp-mail"
            && binding
                .config
                .as_ref()
                .and_then(|c| c.get("authentication"))
                .and_then(serde_json::Value::as_str)
                == Some("none")
        {
            return Ok(ProviderHandle { grant, kind });
        }
        let credential = state.secret.lock().map_err(|_| Denied)?;
        match &*credential {
            Ok(Some(_)) => Ok(ProviderHandle { grant, kind }),
            Ok(None) => Err(MissingCredential),
            Err(_) => Err(InvalidConfiguration),
        }
    }
    pub fn validate_provider(&self, handle: ProviderHandle) -> Result<(), InitializationIssue> {
        self.configure_provider(handle.grant, handle.kind)
            .map(|_| ())
    }
    pub fn provider_configuration(
        &self,
        handle: ProviderHandle,
    ) -> Result<rava_services::Configuration, InitializationIssue> {
        self.validate_provider(handle)?;
        let state = &self.providers.states[&handle.grant.index];
        let a = state
            .request
            .adapter
            .as_ref()
            .ok_or(InitializationIssue::AdapterUnavailable)?;
        rava_services::configure(
            &a.implementation,
            &a.version,
            a.config.as_ref(),
            &state
                .request
                .operations
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        )
        .map_err(|_| InitializationIssue::InvalidConfiguration)
    }
}
