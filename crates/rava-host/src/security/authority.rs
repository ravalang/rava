//! `Rava.Security`'s authority half (Design 64 sections 3, 5 and 6; Design
//! 112, WP07 increment 7): the entropy, secret and secret-export grants, the
//! launch's secret table, and the keyed operations.
//!
//! Grants are host entries of their own kinds; their requests, spent counters
//! and slot snapshots live in one `Authority` table that task hosts share.
//! Secrets and keys are resources of the `rava.security` extension in the
//! extension resource table, so ownership, generation and task checks are the
//! readers' checks. Payloads and snapshots are exact-capacity zeroizing
//! buffers. The table lock is never taken while the authority lock is held.
use super::*;
use crate::extensions::{
    CloseFailure, Commitment, ExtensionResources, GrantRef, Refusal, ResourceDriver, ResourceRef,
    Settlement, TaskId,
};
use crate::transport::Cancellation;
use crate::{Grant, Host, HostError, Kind, Persistence, Request};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use zeroize::{Zeroize, Zeroizing};

/// What a secret slot or create record is for; closed by Design 64.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Purpose {
    Secret,
    EncryptionKey,
    AuthenticationKey,
    SigningKey,
}

impl Purpose {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "secret" => Self::Secret,
            "encryption-key" => Self::EncryptionKey,
            "authentication-key" => Self::AuthenticationKey,
            "signing-key" => Self::SigningKey,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Secret => "secret",
            Self::EncryptionKey => "encryption-key",
            Self::AuthenticationKey => "authentication-key",
            Self::SigningKey => "signing-key",
        }
    }
    /// The resource kind that holds a value of this purpose.
    pub fn kind(self) -> &'static str {
        match self {
            Self::Secret => "Rava.Security.Secret",
            Self::EncryptionKey => "Rava.Security.EncryptionKey",
            Self::AuthenticationKey => "Rava.Security.AuthenticationKey",
            Self::SigningKey => "Rava.Security.SigningKey",
        }
    }
    fn is_key(self) -> bool {
        self != Self::Secret
    }
}

/// How a slot's environment variable encodes its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Base64,
}

/// `EntropyRequest` of Design 64 section 3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntropyRequest {
    pub name: String,
    pub maximum_bytes: u64,
    pub maximum_calls: u64,
}

/// One named slot of a secret request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretSlot {
    pub name: String,
    pub purpose: Purpose,
    pub credential_env: String,
    pub encoding: Encoding,
    pub uses: Vec<String>,
}

/// One create record of a secret request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateRecord {
    pub purpose: Purpose,
    pub uses: Vec<String>,
}

/// `SecretRequest` of Design 64 section 3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretRequest {
    pub name: String,
    pub slots: Vec<SecretSlot>,
    pub create: Vec<CreateRecord>,
    pub maximum_live_handles: u64,
    pub maximum_live_bytes: u64,
    pub maximum_operations: u64,
    pub maximum_password_operations: u64,
    pub maximum_in_flight: u64,
}

/// `SecretExportRequest` of Design 64 section 3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretExportRequest {
    pub name: String,
    pub from: String,
    pub purposes: Vec<Purpose>,
    pub maximum_bytes: u64,
    pub maximum_calls: u64,
}

/// A launch request of one of the three Security kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecurityRequest {
    Entropy(EntropyRequest),
    Secret(SecretRequest),
    Export(SecretExportRequest),
}

impl SecurityRequest {
    pub fn name(&self) -> &str {
        match self {
            Self::Entropy(request) => &request.name,
            Self::Secret(request) => &request.name,
            Self::Export(request) => &request.name,
        }
    }
}

/// `EntropyIssue`, in Design 64's declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntropyIssue {
    Denied,
    TooLarge,
    QuotaExceeded,
    Unavailable,
    Cancelled,
}

/// `SecretIssue`, in Design 64's declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretIssue {
    Denied,
    Missing,
    InvalidMaterial,
    TooLarge,
    QuotaExceeded,
    Busy,
    Cancelled,
}

/// `SecurityIssue`, in Design 64's declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityIssue {
    Malformed,
    UnsupportedProfile,
    TooLarge,
    AuthenticationFailed,
    SecretFailure(SecretIssue),
    EntropyFailure(EntropyIssue),
    Cancelled,
}

/// A refusal that is an execution fault rather than a typed issue: a forged,
/// destroyed or another task's handle, or an allocation the host could not
/// make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityFault {
    Handle(Refusal),
    Exhausted,
}

/// A keyed operation's result: a fault, or the value or its typed issue.
pub type Keyed<T, I> = Result<Result<T, I>, SecurityFault>;

/// The source of operating-system entropy for a launch.
enum Entropy {
    None,
    System(ring::rand::SystemRandom),
    Fixture { seed: [u8; 32], counter: u64 },
}

impl Entropy {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyIssue> {
        use ring::rand::SecureRandom;
        match self {
            Self::None => Err(EntropyIssue::Unavailable),
            Self::System(random) => random.fill(out).map_err(|_| EntropyIssue::Unavailable),
            Self::Fixture { seed, counter } => {
                for chunk in out.chunks_mut(32) {
                    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
                    context.update(b"RAVA-FIXTURE-ENTROPY");
                    context.update(seed);
                    context.update(&counter.to_be_bytes());
                    *counter += 1;
                    let block = context.finish();
                    chunk.copy_from_slice(&block.as_ref()[..chunk.len()]);
                }
                Ok(())
            }
        }
    }
}

/// A slot's resolved launch state.
enum SlotState {
    Missing,
    InvalidMaterial,
    Present(Zeroizing<Vec<u8>>),
}

struct Slot {
    purpose: Purpose,
    uses: Vec<String>,
    state: SlotState,
}

/// The key origin whose seal count Design 64 section 4 bounds: one slot of
/// one grant generation, or one generated key.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Origin {
    Slot {
        grant: usize,
        generation: u64,
        name: String,
    },
    Generated(u64),
}

struct EntropyState {
    request: EntropyRequest,
    bytes: u64,
    calls: u64,
}

struct SecretState {
    request: SecretRequest,
    generation: u64,
    resources: GrantRef,
    slots: BTreeMap<String, Slot>,
    live_handles: u64,
    live_bytes: u64,
    operations: u64,
    password_operations: u64,
    in_flight: u64,
    revoked: bool,
}

struct ExportState {
    request: SecretExportRequest,
    from: usize,
    from_generation: u64,
    bytes: u64,
    calls: u64,
}

enum GrantState {
    Entropy(EntropyState),
    Secret(Box<SecretState>),
    Export(ExportState),
}

/// The launch's Security table, shared with task hosts.
pub(crate) struct Authority {
    entropy: Entropy,
    grants: BTreeMap<usize, GrantState>,
    live_handles: u64,
    live_bytes: u64,
    in_flight: u64,
    password_calls: u64,
    /// Native scratch held by admitted calls (Design 64 section 3).
    scratch: u64,
    slots: usize,
    seals: BTreeMap<Origin, u64>,
    generated: u64,
}

impl std::fmt::Debug for Authority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Authority")
            .field("grants", &self.grants.len())
            .field("live_handles", &self.live_handles)
            .finish()
    }
}

/// The most seals one key origin performs (Design 64 section 4).
const MAX_SEALS: u64 = 1 << 32;

/// What an admitted call reserves with its secret operation: entropy bytes
/// of a grant and, for a seal, one count of its key origin.
struct Reserve<'a> {
    entropy: usize,
    bytes: u64,
    seal: Option<&'a Origin>,
}

impl Authority {
    fn new(entropy: Entropy) -> Self {
        Self {
            entropy,
            grants: BTreeMap::new(),
            live_handles: 0,
            live_bytes: 0,
            in_flight: 0,
            password_calls: 0,
            scratch: 0,
            slots: 0,
            seals: BTreeMap::new(),
            generated: 0,
        }
    }

    fn secret(&mut self, index: usize) -> Option<&mut SecretState> {
        match self.grants.get_mut(&index) {
            Some(GrantState::Secret(state)) => Some(state),
            _ => None,
        }
    }

    /// Return a released resource's charges to its origin and the launch.
    fn release(&mut self, origin: usize, bytes: u64, handle: bool) {
        self.live_bytes = self.live_bytes.saturating_sub(bytes);
        if handle {
            self.live_handles = self.live_handles.saturating_sub(1);
        }
        if let Some(state) = self.secret(origin) {
            state.live_bytes = state.live_bytes.saturating_sub(bytes);
            if handle {
                state.live_handles = state.live_handles.saturating_sub(1);
            }
        }
    }

    /// Whether one operation and one in-flight call of `origin`, a password
    /// operation when `password`, and `scratch` native bytes fit;
    /// QuotaExceeded before Busy.
    fn can_admit(
        &mut self,
        origin: usize,
        password: bool,
        scratch: u64,
    ) -> Result<(), SecretIssue> {
        let launch_busy = self.in_flight >= rava_source::security::MAX_IN_FLIGHT
            || (password && self.password_calls >= rava_source::security::MAX_PASSWORD_CALLS)
            || self.scratch + scratch > rava_source::security::MAX_NATIVE_SCRATCH;
        let state = self.secret(origin).ok_or(SecretIssue::Denied)?;
        if state.operations >= state.request.maximum_operations
            || (password && state.password_operations >= state.request.maximum_password_operations)
        {
            return Err(SecretIssue::QuotaExceeded);
        }
        if launch_busy || state.in_flight >= state.request.maximum_in_flight {
            return Err(SecretIssue::Busy);
        }
        Ok(())
    }

    /// Reserve what `can_admit` checked.
    fn admit(&mut self, origin: usize, password: bool, scratch: u64) -> Result<(), SecretIssue> {
        self.can_admit(origin, password, scratch)?;
        let state = self.secret(origin).ok_or(SecretIssue::Denied)?;
        state.operations += 1;
        state.in_flight += 1;
        if password {
            state.password_operations += 1;
        }
        self.in_flight += 1;
        if password {
            self.password_calls += 1;
        }
        self.scratch += scratch;
        Ok(())
    }

    /// End an admitted call; its spent operations stay spent.
    fn settle(&mut self, origin: usize, password: bool, scratch: u64) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.scratch = self.scratch.saturating_sub(scratch);
        if password {
            self.password_calls = self.password_calls.saturating_sub(1);
        }
        if let Some(state) = self.secret(origin) {
            state.in_flight = state.in_flight.saturating_sub(1);
        }
    }

    /// Whether a new resource of `bytes` fits its origin's and the launch's
    /// live allowances.
    fn fits(&mut self, origin: usize, bytes: u64) -> Result<(), SecretIssue> {
        let launch = self.live_handles < rava_source::security::MAX_LIVE_HANDLES
            && self.live_bytes + bytes <= rava_source::security::MAX_LIVE_BYTES;
        let state = self.secret(origin).ok_or(SecretIssue::Denied)?;
        if !launch
            || state.live_handles >= state.request.maximum_live_handles
            || state.live_bytes + bytes > state.request.maximum_live_bytes
        {
            return Err(SecretIssue::QuotaExceeded);
        }
        Ok(())
    }

    fn charge(&mut self, origin: usize, bytes: u64) {
        self.live_handles += 1;
        self.live_bytes += bytes;
        if let Some(state) = self.secret(origin) {
            state.live_handles += 1;
            state.live_bytes += bytes;
        }
    }

    /// Reserve `count` bytes and one call of an entropy grant.
    fn spend_entropy(&mut self, index: usize, count: u64) -> Result<(), EntropyIssue> {
        let Some(GrantState::Entropy(state)) = self.grants.get_mut(&index) else {
            return Err(EntropyIssue::Denied);
        };
        if state.calls >= state.request.maximum_calls
            || state.bytes + count > state.request.maximum_bytes
        {
            return Err(EntropyIssue::QuotaExceeded);
        }
        state.calls += 1;
        state.bytes += count;
        Ok(())
    }

    fn entropy_fits(&self, index: usize, count: u64) -> Result<(), EntropyIssue> {
        match self.grants.get(&index) {
            Some(GrantState::Entropy(state))
                if state.calls < state.request.maximum_calls
                    && state.bytes + count <= state.request.maximum_bytes =>
            {
                Ok(())
            }
            Some(GrantState::Entropy(_)) => Err(EntropyIssue::QuotaExceeded),
            _ => Err(EntropyIssue::Denied),
        }
    }

    /// Wipe a revoked origin's slot snapshots and free their bytes.
    fn revoke_secret(&mut self, index: usize) {
        let mut freed = 0;
        if let Some(state) = self.secret(index) {
            state.revoked = true;
            for slot in state.slots.values_mut() {
                if let SlotState::Present(bytes) = &mut slot.state {
                    freed += bytes.len() as u64;
                    bytes.zeroize();
                    slot.state = SlotState::Missing;
                }
            }
            state.live_bytes = state.live_bytes.saturating_sub(freed);
        }
        self.live_bytes = self.live_bytes.saturating_sub(freed);
    }
}

/// What a new resource will hold.
struct Fresh {
    purpose: Purpose,
    uses: Vec<String>,
    seal_origin: Origin,
    payload: Zeroizing<Vec<u8>>,
}

/// Slot values a test host supplies instead of the process environment.
pub type SlotValues = [(String, Option<Vec<u8>>)];

/// Secret or key bytes held by one resource.
pub struct Material {
    purpose: Purpose,
    uses: Vec<String>,
    origin: usize,
    seal_origin: Origin,
    payload: Zeroizing<Vec<u8>>,
    charged: u64,
    authority: Arc<Mutex<Authority>>,
}

impl Material {
    fn wipe(&mut self) {
        if self.charged > 0 || !self.payload.is_empty() {
            self.payload.zeroize();
            let bytes = std::mem::take(&mut self.charged);
            lock(&self.authority).release(self.origin, bytes, false);
        }
    }
}

impl ResourceDriver for Material {
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        Ok(Settlement {
            commitment: Commitment::NotCommitted,
            detail: String::new(),
        })
    }
    fn cancel(&mut self) {}
    fn release(&mut self) {
        self.payload.zeroize();
        let bytes = std::mem::take(&mut self.charged);
        lock(&self.authority).release(self.origin, bytes, true);
    }
    fn revoke(&mut self) {
        self.wipe();
    }
    fn secret(&mut self) -> Option<&mut Material> {
        Some(self)
    }
}

fn lock(authority: &Mutex<Authority>) -> MutexGuard<'_, Authority> {
    authority
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Copy `bytes` into an exact-capacity zeroizing buffer.
fn exact_copy(bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityFault> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(bytes.len())
        .map_err(|_| SecurityFault::Exhausted)?;
    copy.extend_from_slice(bytes);
    Ok(Zeroizing::new(copy))
}

/// The exact `uses` of a slot or create record, already validated.
fn uses_of(uses: &[String]) -> Vec<String> {
    uses.to_vec()
}

impl SecretRequest {
    /// Schema validation before any value is read (Design 64 section 3).
    pub(crate) fn validate(&self) -> Result<(), HostError> {
        let refuse = |field: &str, requirement: &str| {
            Err(HostError::request(&self.name, field, requirement))
        };
        if self.slots.len() > rava_source::security::MAX_SLOTS_PER_REQUEST {
            return refuse("slots", "Declare at most 64 slots in one secret grant.");
        }
        let mut names = std::collections::BTreeSet::new();
        for slot in &self.slots {
            if !rava_source::security::valid_identifier(&slot.name) || !names.insert(&slot.name) {
                return refuse(
                    "slots",
                    "Give each slot a unique name of the form [A-Za-z_][A-Za-z0-9_]{0,127}.",
                );
            }
            if !rava_source::environment::valid_name(slot.credential_env.as_bytes()) {
                return refuse(
                    "credential_env",
                    "Name an environment variable of the form [A-Za-z_][A-Za-z0-9_]*, at most 128 bytes.",
                );
            }
            if slot.purpose.is_key() && slot.encoding != Encoding::Base64 {
                return refuse("encoding", "A key slot uses base64 encoding.");
            }
            valid_uses(&self.name, slot.purpose, &slot.uses)?;
        }
        let mut purposes = std::collections::BTreeSet::new();
        for record in &self.create {
            if !purposes.insert(record.purpose) {
                return refuse("create", "List each purpose in at most one create record.");
            }
            valid_uses(&self.name, record.purpose, &record.uses)?;
        }
        // A key's environment variable is never another slot's of another purpose.
        for slot in &self.slots {
            if self.slots.iter().any(|other| {
                other.credential_env == slot.credential_env
                    && other.purpose != slot.purpose
                    && (slot.purpose.is_key() || other.purpose.is_key())
            }) {
                return refuse(
                    "credential_env",
                    "A key's environment variable cannot be selected by a slot of another purpose.",
                );
            }
        }
        Ok(())
    }
}

fn valid_uses(name: &str, purpose: Purpose, uses: &[String]) -> Result<(), HostError> {
    let allowed = rava_source::security::uses(purpose.name()).unwrap_or(&[]);
    let mut seen = std::collections::BTreeSet::new();
    for item in uses {
        if !allowed.contains(&item.as_str()) || !seen.insert(item) {
            let mut error = HostError::request(
                name,
                "uses",
                "List each use once, from the uses this purpose admits.",
            );
            error.fact(rava_source::diagnostic::FactValue::Alternatives {
                namespace: "use".into(),
                owner: Some(purpose.name().into()),
                names: allowed.iter().map(|item| (*item).into()).collect(),
            });
            return Err(error);
        }
    }
    Ok(())
}

impl SecretExportRequest {
    pub(crate) fn validate(&self) -> Result<(), HostError> {
        if !rava_source::security::valid_identifier(&self.from) {
            return Err(HostError::request(
                &self.name,
                "from",
                "Name the secret grant to export from, of the form [A-Za-z_][A-Za-z0-9_]{0,127}.",
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        if !self.purposes.iter().all(|purpose| seen.insert(*purpose)) {
            return Err(HostError::request(
                &self.name,
                "purposes",
                "List each purpose once.",
            ));
        }
        Ok(())
    }
}

/// Decode a slot's raw environment bytes into its launch state.
fn resolve_slot(slot: &SecretSlot, raw: Option<Vec<u8>>) -> SlotState {
    use base64::Engine as _;
    let Some(raw) = raw.map(Zeroizing::new) else {
        return SlotState::Missing;
    };
    if raw.len() > rava_source::security::MAX_SLOT_ENVIRONMENT_BYTES {
        return SlotState::InvalidMaterial;
    }
    let decoded = match slot.encoding {
        Encoding::Utf8 => match std::str::from_utf8(&raw) {
            Ok(_) => exact_copy(&raw).ok(),
            Err(_) => None,
        },
        Encoding::Base64 => base64::engine::general_purpose::STANDARD
            .decode(&*raw)
            .ok()
            .map(Zeroizing::new)
            .and_then(|bytes| exact_copy(&bytes).ok()),
    };
    match decoded {
        Some(bytes) if slot.purpose.is_key() && bytes.len() != 32 => SlotState::InvalidMaterial,
        Some(bytes) if bytes.len() > SECRET_MAX => SlotState::InvalidMaterial,
        Some(bytes) => SlotState::Present(bytes),
        None => SlotState::InvalidMaterial,
    }
}

/// The process environment's bytes for `name`.
fn environment_bytes(name: &str) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStringExt;
    std::env::var_os(name).map(|value| value.into_vec())
}

impl Host {
    /// The launch's Security table, created on first use: release hosts draw
    /// from the operating system, memory hosts have no entropy provider.
    fn authority(&mut self) -> Arc<Mutex<Authority>> {
        self.security
            .get_or_insert_with(|| {
                Arc::new(Mutex::new(Authority::new(if self.memory {
                    Entropy::None
                } else {
                    Entropy::System(ring::rand::SystemRandom::new())
                })))
            })
            .clone()
    }

    fn shared_authority(&self) -> Option<&Arc<Mutex<Authority>>> {
        self.security.as_ref()
    }

    /// The slot variables of the installed secret grants that are not revoked.
    pub(crate) fn secret_slot_variables(&self) -> Vec<String> {
        let Some(authority) = self.shared_authority() else {
            return Vec::new();
        };
        lock(authority)
            .grants
            .values()
            .filter_map(|state| match state {
                GrantState::Secret(secret) if !secret.revoked => Some(secret),
                _ => None,
            })
            .flat_map(|secret| secret.request.slots.iter())
            .map(|slot| slot.credential_env.clone())
            .collect()
    }

    /// The extension resource table, created with the registered extensions
    /// when a secret grant is installed first.
    fn security_table(&mut self) -> Arc<Mutex<ExtensionResources>> {
        let id = self.id;
        self.resources
            .get_or_insert_with(|| {
                Arc::new(Mutex::new(ExtensionResources::new(
                    id,
                    rava_source::extensions::registered(),
                )))
            })
            .clone()
    }

    fn resource_lock(&self) -> Result<MutexGuard<'_, ExtensionResources>, SecurityFault> {
        self.resources
            .as_ref()
            .map(|table| table.lock().unwrap_or_else(|e| e.into_inner()))
            .ok_or(SecurityFault::Handle(Refusal::UnknownKind))
    }

    /// Use fixture entropy for this run: SHA-256 of `RAVA-FIXTURE-ENTROPY`,
    /// the seed and a block counter. Test hosts only; nothing a program or
    /// manifest supplies selects it.
    pub fn install_fixture_entropy(&mut self, seed: [u8; 32]) -> Result<(), HostError> {
        if !self.test {
            return Err(HostError::state(
                "install fixture entropy",
                "the host draws entropy from the operating system",
                "Create an explicit test host before installing fixture entropy.",
            ));
        }
        lock(&self.authority()).entropy = Entropy::Fixture { seed, counter: 0 };
        Ok(())
    }

    /// The host entry of a Security grant; its budgets live in its request,
    /// so the entry's own maximum is a placeholder of one.
    fn security_entry(&mut self, name: &str, kind: Kind) -> Result<Grant, HostError> {
        self.grant_entry(Request {
            file_policy: None,
            provider: None,
            name: name.into(),
            kind,
            root: None,
            maximum: 1,
            persistence: Persistence::Accepted,
        })
    }

    /// Install an entropy grant.
    pub fn entropy_grant(&mut self, request: EntropyRequest) -> Result<Grant, HostError> {
        self.require_io_work("install entropy grant")?;
        if !rava_source::security::valid_identifier(&request.name) {
            return Err(HostError::request(
                &request.name,
                "name",
                "Name the grant [A-Za-z_][A-Za-z0-9_]{0,127}.",
            ));
        }
        let grant = self.security_entry(&request.name, Kind::Entropy)?;
        lock(&self.authority()).grants.insert(
            grant.index,
            GrantState::Entropy(EntropyState {
                request,
                bytes: 0,
                calls: 0,
            }),
        );
        Ok(grant)
    }

    /// Install a secret grant, resolving its slots from the process
    /// environment once.
    pub fn secret_grant(&mut self, request: SecretRequest) -> Result<Grant, HostError> {
        self.install_secret(request, environment_bytes)
    }

    /// Install a secret grant from explicit slot values; test hosts only.
    pub fn secret_grant_with(
        &mut self,
        request: SecretRequest,
        values: &[(String, Option<Vec<u8>>)],
    ) -> Result<Grant, HostError> {
        if !self.test {
            return Err(HostError::state(
                "install fixed secret slots",
                "the host reads the process environment",
                "Create an explicit test host before supplying slot values.",
            ));
        }
        self.install_secret(request, |name| {
            values
                .iter()
                .find(|(candidate, _)| candidate == name)
                .and_then(|(_, value)| value.clone())
        })
    }

    fn install_secret(
        &mut self,
        request: SecretRequest,
        mut read: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<Grant, HostError> {
        self.require_io_work("install secret grant")?;
        if !rava_source::security::valid_identifier(&request.name) {
            return Err(HostError::request(
                &request.name,
                "name",
                "Name the grant [A-Za-z_][A-Za-z0-9_]{0,127}.",
            ));
        }
        request.validate()?;
        // A key's variable is never also a provider credential.
        for entry in &self.entries {
            if let Some(provider) = &entry.request.provider
                && request.slots.iter().any(|slot| {
                    slot.purpose.is_key() && slot.credential_env == provider.credential_env
                })
            {
                return Err(HostError::request(
                    &request.name,
                    "credential_env",
                    "A key slot cannot select a provider credential name.",
                ));
            }
        }
        // A slot's value reaches the program only through a secret-export grant, so its variable
        // is never also an environment grant's name or an HTTP client credential.
        if request.slots.iter().any(|slot| {
            self.environment_selects(&slot.credential_env)
                || self
                    .http_credential_names()
                    .any(|name| *name == slot.credential_env)
        }) {
            return Err(HostError::request(
                &request.name,
                "credential_env",
                "A slot's environment variable cannot be selected by an environment grant or be an HTTP client credential.",
            ));
        }
        let authority = self.authority();
        {
            let table = lock(&authority);
            if table.slots + request.slots.len() > rava_source::security::MAX_SLOTS_PER_LAUNCH {
                return Err(HostError::limit(
                    "install secret grant",
                    "secret slots",
                    rava_source::security::MAX_SLOTS_PER_LAUNCH,
                    table.slots + request.slots.len(),
                ));
            }
        }
        // Resolve every slot before publishing the grant; a failure drops
        // (and wipes) the snapshots already read.
        let allowance = request
            .maximum_live_bytes
            .min(rava_source::security::MAX_LIVE_BYTES);
        let mut retained = 0u64;
        let mut slots = BTreeMap::new();
        for slot in &request.slots {
            let state = resolve_slot(slot, read(&slot.credential_env));
            if let SlotState::Present(bytes) = &state {
                retained += bytes.len() as u64;
                let launch = lock(&authority).live_bytes;
                if retained > allowance || launch + retained > rava_source::security::MAX_LIVE_BYTES
                {
                    return Err(HostError::limit(
                        "install secret grant",
                        "retained secret bytes",
                        allowance as usize,
                        retained as usize,
                    ));
                }
            }
            slots.insert(
                slot.name.clone(),
                Slot {
                    purpose: slot.purpose,
                    uses: uses_of(&slot.uses),
                    state,
                },
            );
        }
        let resources = self
            .security_table()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .issue_grant("Rava.Security.SecretGrant")
            .map_err(|_| HostError::internal("install secret grant", "no secret grant kind"))?;
        let grant = self.security_entry(&request.name, Kind::Secret)?;
        let mut table = lock(&authority);
        table.slots += request.slots.len();
        table.live_bytes += retained;
        table.grants.insert(
            grant.index,
            GrantState::Secret(Box::new(SecretState {
                request,
                generation: grant.generation,
                resources,
                slots,
                live_handles: 0,
                live_bytes: retained,
                operations: 0,
                password_operations: 0,
                in_flight: 0,
                revoked: false,
            })),
        );
        Ok(grant)
    }

    /// Install a secret-export grant bound to the installed secret grant
    /// `from` of the same launch.
    pub fn secret_export_grant(
        &mut self,
        request: SecretExportRequest,
        from: Grant,
    ) -> Result<Grant, HostError> {
        self.require_io_work("install secret-export grant")?;
        if !rava_source::security::valid_identifier(&request.name) {
            return Err(HostError::request(
                &request.name,
                "name",
                "Name the grant [A-Za-z_][A-Za-z0-9_]{0,127}.",
            ));
        }
        request.validate()?;
        let origin = self.entry(from, Kind::Secret).map_err(|_| {
            HostError::request(
                &request.name,
                "from",
                "Name a secret grant that this launch selects.",
            )
        })?;
        if origin.request.name != request.from {
            return Err(HostError::request(
                &request.name,
                "from",
                "Name a secret grant that this launch selects.",
            ));
        }
        let grant = self.security_entry(&request.name, Kind::SecretExport)?;
        lock(&self.authority()).grants.insert(
            grant.index,
            GrantState::Export(ExportState {
                request,
                from: from.index,
                from_generation: from.generation,
                bytes: 0,
                calls: 0,
            }),
        );
        Ok(grant)
    }

    /// Revoke a Security grant's shared state: a secret grant's snapshots and
    /// open payloads are wiped; destroy stays admitted.
    pub(crate) fn revoke_security(&mut self, index: usize) {
        let Some(authority) = self.security.clone() else {
            return;
        };
        let resources = {
            let mut table = lock(&authority);
            let resources = table.secret(index).map(|state| state.resources);
            table.revoke_secret(index);
            resources
        };
        if let (Some(grant), Some(table)) = (resources, self.resources.clone()) {
            table
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .revoke(grant);
        }
    }

    fn live(&self, g: Grant, kind: Kind) -> bool {
        self.entry(g, kind).is_ok()
    }

    /// Whether the entry behind `index` is still active, for the
    /// publication check.
    fn origin_active(&self, index: usize) -> bool {
        self.entries
            .get(index)
            .is_some_and(|entry| entry.active.load(Ordering::Acquire))
    }

    fn security_ticket(&self) -> Option<crate::process_guard::Ticket> {
        let policy = self.io_work()?;
        policy.process_guard.reserve(policy.cleanup_grace).ok()
    }

    /// `secure bytes(count:using:)`: the grant, then the count, then the
    /// allowance, then cancellation, then the provider. A count that does
    /// not fit `usize` is TooLarge.
    pub fn secure_bytes(
        &self,
        g: Grant,
        count: Option<usize>,
        cancellation: &Cancellation,
    ) -> Result<Result<Vec<u8>, EntropyIssue>, SecurityFault> {
        let Some(authority) = self
            .shared_authority()
            .filter(|_| self.live(g, Kind::Entropy))
        else {
            return Ok(Err(EntropyIssue::Denied));
        };
        let count = match count {
            Some(count) if count <= ENTROPY_CALL_MAX => count,
            _ => return Ok(Err(EntropyIssue::TooLarge)),
        };
        if let Err(issue) = lock(authority).spend_entropy(g.index, count as u64) {
            return Ok(Err(issue));
        }
        if cancellation.is_cancelled() {
            return Ok(Err(EntropyIssue::Cancelled));
        }
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| SecurityFault::Exhausted)?;
        out.resize(count, 0);
        if count > 0 {
            let ticket = self.security_ticket();
            let filled = lock(authority).entropy.fill(&mut out);
            if let Some(ticket) = ticket {
                ticket.settle();
            }
            if let Err(issue) = filled {
                return Ok(Err(issue));
            }
        }
        if cancellation.is_cancelled() {
            out.zeroize();
            return Ok(Err(EntropyIssue::Cancelled));
        }
        Ok(Ok(out))
    }

    /// `new identifier(using:)`: 16 secure bytes.
    pub fn new_identifier(
        &self,
        g: Grant,
        cancellation: &Cancellation,
    ) -> Result<Result<Vec<u8>, EntropyIssue>, SecurityFault> {
        self.secure_bytes(g, Some(16), cancellation)
    }

    /// Acquire a new resource owning `fresh.payload`, after the caller
    /// reserved its operation; the publication check comes last.
    fn acquire_material(
        &self,
        task: TaskId,
        origin: usize,
        fresh: Fresh,
        cancellation: &Cancellation,
    ) -> Result<Result<ResourceRef, SecretIssue>, SecurityFault> {
        let Fresh {
            purpose,
            uses,
            seal_origin,
            payload,
        } = fresh;
        let Some(authority) = self.shared_authority().cloned() else {
            return Ok(Err(SecretIssue::Denied));
        };
        let bytes = payload.len() as u64;
        let grant = {
            let mut table = lock(&authority);
            if let Err(issue) = table.fits(origin, bytes) {
                return Ok(Err(issue));
            }
            let Some(state) = table.secret(origin) else {
                return Ok(Err(SecretIssue::Denied));
            };
            let grant = state.resources;
            table.charge(origin, bytes);
            grant
        };
        let material = Material {
            purpose,
            uses,
            origin,
            seal_origin,
            payload,
            charged: bytes,
            authority: authority.clone(),
        };
        let acquired =
            self.resource_lock()?
                .acquire(grant, purpose.kind(), task, bytes, move || {
                    Ok(Box::new(material) as Box<dyn ResourceDriver>)
                });
        let token = match acquired {
            Ok(Ok(token)) => token,
            // The driver was dropped unpublished; return its charges.
            Ok(Err(_)) | Err(Refusal::Revoked) => {
                lock(&authority).release(origin, bytes, true);
                return Ok(Err(SecretIssue::Denied));
            }
            Err(refusal) => {
                lock(&authority).release(origin, bytes, true);
                return Err(SecurityFault::Handle(refusal));
            }
        };
        // Publication: revocation or cancellation that won discards the
        // resource, which releases its charges once.
        let stop = if !self.origin_active(origin) {
            Some(SecretIssue::Denied)
        } else if cancellation.is_cancelled() {
            Some(SecretIssue::Cancelled)
        } else {
            None
        };
        if let Some(issue) = stop {
            let _ = self.resource_lock()?.fault(token, task);
            return Ok(Err(issue));
        }
        Ok(Ok(token))
    }

    /// `protect bytes(value:using:)`.
    pub fn protect_bytes(
        &self,
        task: TaskId,
        g: Grant,
        value: &[u8],
        cancellation: &Cancellation,
    ) -> Keyed<ResourceRef, SecretIssue> {
        let Some(authority) = self
            .shared_authority()
            .filter(|_| self.live(g, Kind::Secret))
        else {
            return Ok(Err(SecretIssue::Denied));
        };
        let uses = {
            let mut table = lock(authority);
            let Some(state) = table.secret(g.index) else {
                return Ok(Err(SecretIssue::Denied));
            };
            let Some(record) = state
                .request
                .create
                .iter()
                .find(|record| record.purpose == Purpose::Secret)
            else {
                return Ok(Err(SecretIssue::Denied));
            };
            record.uses.clone()
        };
        if value.len() > SECRET_MAX {
            return Ok(Err(SecretIssue::TooLarge));
        }
        if let Err(issue) = lock(authority).fits(g.index, value.len() as u64) {
            return Ok(Err(issue));
        }
        if let Err(issue) = lock(authority).admit(g.index, false, 0) {
            return Ok(Err(issue));
        }
        let result = (|| {
            if cancellation.is_cancelled() {
                return Ok(Err(SecretIssue::Cancelled));
            }
            let payload = exact_copy(value)?;
            let generated = {
                let mut table = lock(authority);
                table.generated += 1;
                table.generated
            };
            self.acquire_material(
                task,
                g.index,
                Fresh {
                    purpose: Purpose::Secret,
                    uses,
                    seal_origin: Origin::Generated(generated),
                    payload,
                },
                cancellation,
            )
        })();
        lock(authority).settle(g.index, false, 0);
        result
    }

    /// `open secret`, `open encryption key`, `open authentication key` and
    /// `open signing key`: a slot of exactly `purpose`.
    pub fn open_slot(
        &self,
        task: TaskId,
        g: Grant,
        name: &str,
        purpose: Purpose,
        cancellation: &Cancellation,
    ) -> Keyed<ResourceRef, SecretIssue> {
        let Some(authority) = self
            .shared_authority()
            .filter(|_| self.live(g, Kind::Secret))
        else {
            return Ok(Err(SecretIssue::Denied));
        };
        let (payload, uses, generation) = {
            let mut table = lock(authority);
            let Some(state) = table.secret(g.index) else {
                return Ok(Err(SecretIssue::Denied));
            };
            let generation = state.generation;
            // An unlisted name and a slot of another purpose look the same.
            let Some(slot) = state.slots.get(name).filter(|slot| slot.purpose == purpose) else {
                return Ok(Err(SecretIssue::Denied));
            };
            match &slot.state {
                SlotState::Missing => return Ok(Err(SecretIssue::Missing)),
                SlotState::InvalidMaterial => return Ok(Err(SecretIssue::InvalidMaterial)),
                SlotState::Present(bytes) => (exact_copy(bytes)?, slot.uses.clone(), generation),
            }
        };
        if let Err(issue) = lock(authority).fits(g.index, payload.len() as u64) {
            return Ok(Err(issue));
        }
        if let Err(issue) = lock(authority).admit(g.index, false, 0) {
            return Ok(Err(issue));
        }
        let result = if cancellation.is_cancelled() {
            Ok(Err(SecretIssue::Cancelled))
        } else {
            self.acquire_material(
                task,
                g.index,
                Fresh {
                    purpose,
                    uses,
                    seal_origin: Origin::Slot {
                        grant: g.index,
                        generation,
                        name: name.into(),
                    },
                    payload,
                },
                cancellation,
            )
        };
        lock(authority).settle(g.index, false, 0);
        result
    }

    /// `new encryption key`, `new authentication key` and `new signing key`:
    /// both grants first, then both quotas together, then the entropy.
    pub fn new_key(
        &self,
        task: TaskId,
        secrets: Grant,
        entropy: Grant,
        purpose: Purpose,
        cancellation: &Cancellation,
    ) -> Keyed<ResourceRef, SecurityIssue> {
        use SecurityIssue::{EntropyFailure, SecretFailure};
        let Some(authority) = self
            .shared_authority()
            .filter(|_| self.live(secrets, Kind::Secret))
        else {
            return Ok(Err(SecretFailure(SecretIssue::Denied)));
        };
        let uses = {
            let mut table = lock(authority);
            let Some(record) = table.secret(secrets.index).and_then(|state| {
                state
                    .request
                    .create
                    .iter()
                    .find(|record| record.purpose == purpose)
                    .map(|record| record.uses.clone())
            }) else {
                return Ok(Err(SecretFailure(SecretIssue::Denied)));
            };
            record
        };
        if !self.live(entropy, Kind::Entropy) {
            return Ok(Err(EntropyFailure(EntropyIssue::Denied)));
        }
        // Reserve both counters together: an admission failure spends neither.
        {
            let mut table = lock(authority);
            if let Err(issue) = table
                .fits(secrets.index, 32)
                .and_then(|_| table.can_admit(secrets.index, false, 0))
            {
                return Ok(Err(SecretFailure(issue)));
            }
            if let Err(issue) = table.entropy_fits(entropy.index, 32) {
                return Ok(Err(EntropyFailure(issue)));
            }
            table
                .admit(secrets.index, false, 0)
                .expect("checked admission");
            table
                .spend_entropy(entropy.index, 32)
                .expect("checked entropy allowance");
        }
        let result = (|| {
            if cancellation.is_cancelled() {
                return Ok(Err(SecurityIssue::Cancelled));
            }
            let mut seed = Zeroizing::new(vec![0u8; 32]);
            let ticket = self.security_ticket();
            let filled = lock(authority).entropy.fill(&mut seed);
            if let Some(ticket) = ticket {
                ticket.settle();
            }
            if let Err(issue) = filled {
                return Ok(Err(EntropyFailure(issue)));
            }
            let generated = {
                let mut table = lock(authority);
                table.generated += 1;
                table.generated
            };
            Ok(self
                .acquire_material(
                    task,
                    secrets.index,
                    Fresh {
                        purpose,
                        uses,
                        seal_origin: Origin::Generated(generated),
                        payload: seed,
                    },
                    cancellation,
                )?
                .map_err(|issue| match issue {
                    SecretIssue::Cancelled => SecurityIssue::Cancelled,
                    issue => SecretFailure(issue),
                }))
        })();
        lock(authority).settle(secrets.index, false, 0);
        result
    }

    /// Borrow a resource of `purpose` for one call needing `right`: a
    /// revoked origin or a missing right is Denied; any other refusal is a
    /// fault. `body` runs with the table unlocked and the resource in use.
    fn with_material<T>(
        &self,
        task: TaskId,
        token: ResourceRef,
        purpose: Purpose,
        right: &str,
        body: impl FnOnce(&mut Material) -> Keyed<T, SecretIssue>,
    ) -> Keyed<T, SecretIssue> {
        if token.kind() != purpose.kind() {
            return Err(SecurityFault::Handle(Refusal::WrongKind));
        }
        let mut used = match self.resource_lock()?.begin_use(token, task) {
            Ok(used) => used,
            Err(Refusal::Revoked) => return Ok(Err(SecretIssue::Denied)),
            Err(refusal) => return Err(SecurityFault::Handle(refusal)),
        };
        let result = match used.driver.secret() {
            Some(material) if material.purpose == purpose => {
                if material.uses.iter().any(|item| item == right) {
                    body(material)
                } else {
                    Ok(Err(SecretIssue::Denied))
                }
            }
            _ => Err(SecurityFault::Handle(Refusal::WrongKind)),
        };
        if let Ok(mut table) = self.resource_lock() {
            table.end_use(used);
        }
        result
    }

    /// Admit one operation of `origin`, run `work`, then settle and apply the
    /// publication check: a revoked origin is Denied, cancellation Cancelled.
    fn admitted<T>(
        &self,
        origin: usize,
        password: bool,
        scratch: u64,
        reserve: Option<Reserve<'_>>,
        cancellation: &Cancellation,
        work: impl FnOnce() -> Keyed<T, SecurityIssue>,
    ) -> Keyed<T, SecurityIssue> {
        let Some(authority) = self.shared_authority() else {
            return Ok(Err(SecurityIssue::SecretFailure(SecretIssue::Denied)));
        };
        // One reservation: the secret operation, then the entropy and the
        // seal count; a refusal spends none of them.
        {
            let mut table = lock(authority);
            if let Err(issue) = table.can_admit(origin, password, scratch) {
                return Ok(Err(SecurityIssue::SecretFailure(issue)));
            }
            if let Some(reserve) = &reserve {
                if let Err(issue) = table.entropy_fits(reserve.entropy, reserve.bytes) {
                    return Ok(Err(SecurityIssue::EntropyFailure(issue)));
                }
                if reserve
                    .seal
                    .is_some_and(|seal| table.seals.get(seal).is_some_and(|n| *n >= MAX_SEALS))
                {
                    return Ok(Err(SecurityIssue::SecretFailure(
                        SecretIssue::QuotaExceeded,
                    )));
                }
            }
            table
                .admit(origin, password, scratch)
                .expect("checked admission");
            if let Some(reserve) = &reserve {
                table
                    .spend_entropy(reserve.entropy, reserve.bytes)
                    .expect("checked entropy allowance");
                if let Some(seal) = reserve.seal {
                    *table.seals.entry(seal.clone()).or_insert(0) += 1;
                }
            }
        }
        let result = if cancellation.is_cancelled() {
            Ok(Err(SecurityIssue::Cancelled))
        } else {
            let ticket = self.security_ticket();
            let result = work();
            if let Some(ticket) = ticket {
                ticket.settle();
            }
            match result {
                Ok(Ok(_)) if !self.origin_active(origin) => {
                    Ok(Err(SecurityIssue::SecretFailure(SecretIssue::Denied)))
                }
                Ok(Ok(_)) if cancellation.is_cancelled() => Ok(Err(SecurityIssue::Cancelled)),
                result => result,
            }
        };
        lock(authority).settle(origin, password, scratch);
        result
    }

    /// A keyed operation: borrow the resource, then run `body`; the
    /// resource's own issues become SecretFailure.
    fn keyed<T>(
        &self,
        task: TaskId,
        token: ResourceRef,
        purpose: Purpose,
        right: &str,
        body: impl FnOnce(&mut Material) -> Keyed<T, SecurityIssue>,
    ) -> Keyed<T, SecurityIssue> {
        let mut inner = None;
        let outer = self.with_material(task, token, purpose, right, |material| {
            inner = Some(body(material));
            Ok(Ok(()))
        })?;
        match outer {
            Err(issue) => Ok(Err(SecurityIssue::SecretFailure(issue))),
            Ok(()) => inner.expect("body ran"),
        }
    }

    /// `verification key(for:)`.
    pub fn verification_key_for(
        &self,
        task: TaskId,
        token: ResourceRef,
        cancellation: &Cancellation,
    ) -> Keyed<[u8; 32], SecurityIssue> {
        self.keyed(
            task,
            token,
            Purpose::SigningKey,
            "verification-key",
            |material| {
                let origin = material.origin;
                self.admitted(origin, false, 0, None, cancellation, || {
                    let seed: [u8; 32] = exact(&material.payload)
                        .map_err(|_| SecurityFault::Handle(Refusal::Settled))?;
                    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
                    Ok(Ok(key.verifying_key().to_bytes()))
                })
            },
        )
    }

    /// `authenticate bytes(content:context:using:)`.
    pub fn authenticate_bytes(
        &self,
        task: TaskId,
        token: ResourceRef,
        content: &[u8],
        context: &[u8],
        cancellation: &Cancellation,
    ) -> Keyed<[u8; 32], SecurityIssue> {
        self.keyed(
            task,
            token,
            Purpose::AuthenticationKey,
            "authenticate",
            |material| {
                let scratch = match frame_scratch(content, context) {
                    Ok(scratch) => scratch,
                    Err(issue) => return Ok(Err(issue)),
                };
                let origin = material.origin;
                self.admitted(origin, false, scratch, None, cancellation, || {
                    let framed = framed(HMAC_TAG, context, content)?;
                    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &material.payload);
                    let tag = ring::hmac::sign(&key, &framed);
                    Ok(Ok(
                        exact(tag.as_ref()).expect("HMAC-SHA256 tags are 32 bytes")
                    ))
                })
            },
        )
    }

    /// `verify authenticator(value:for:context:using:)`: a wrong tag is
    /// `perfect false`.
    pub fn verify_authenticator(
        &self,
        task: TaskId,
        token: ResourceRef,
        tag: &[u8],
        content: &[u8],
        context: &[u8],
        cancellation: &Cancellation,
    ) -> Keyed<bool, SecurityIssue> {
        self.keyed(
            task,
            token,
            Purpose::AuthenticationKey,
            "verify-authenticator",
            |material| {
                let scratch = match frame_scratch(content, context) {
                    Ok(scratch) => scratch,
                    Err(issue) => return Ok(Err(issue)),
                };
                let origin = material.origin;
                self.admitted(origin, false, scratch, None, cancellation, || {
                    let framed = framed(HMAC_TAG, context, content)?;
                    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &material.payload);
                    Ok(Ok(ring::hmac::verify(&key, &framed, tag).is_ok()))
                })
            },
        )
    }

    /// `sign bytes(content:context:using:)`.
    pub fn sign_bytes(
        &self,
        task: TaskId,
        token: ResourceRef,
        content: &[u8],
        context: &[u8],
        cancellation: &Cancellation,
    ) -> Keyed<[u8; 64], SecurityIssue> {
        use ed25519_dalek::Signer;
        self.keyed(task, token, Purpose::SigningKey, "sign", |material| {
            let scratch = match frame_scratch(content, context) {
                Ok(scratch) => scratch,
                Err(issue) => return Ok(Err(issue)),
            };
            let origin = material.origin;
            self.admitted(origin, false, scratch, None, cancellation, || {
                let framed = framed(SIGNATURE_TAG, context, content)?;
                let seed: [u8; 32] = exact(&material.payload)
                    .map_err(|_| SecurityFault::Handle(Refusal::Settled))?;
                let key = ed25519_dalek::SigningKey::from_bytes(&seed);
                Ok(Ok(key.sign(&framed).to_bytes()))
            })
        })
    }

    /// `seal bytes(content:context:using:entropy:)`: the key, then the
    /// entropy grant, then the bounds, then the operation, the seal count and
    /// the nonce bytes together, then the nonce, then the AEAD.
    pub fn seal_bytes(
        &self,
        task: TaskId,
        token: ResourceRef,
        entropy: Grant,
        content: &[u8],
        context: &[u8],
        cancellation: &Cancellation,
    ) -> Keyed<Vec<u8>, SecurityIssue> {
        use SecurityIssue::{EntropyFailure, SecretFailure};
        self.keyed(task, token, Purpose::EncryptionKey, "seal", |material| {
            if !self.live(entropy, Kind::Entropy) {
                return Ok(Err(EntropyFailure(EntropyIssue::Denied)));
            }
            if content.len() > MESSAGE_MAX || context.len() > CONTEXT_MAX {
                return Ok(Err(SecurityIssue::TooLarge));
            }
            let Some(authority) = self.shared_authority() else {
                return Ok(Err(SecretFailure(SecretIssue::Denied)));
            };
            let reserve = Reserve {
                entropy: entropy.index,
                bytes: 24,
                seal: Some(&material.seal_origin),
            };
            // The envelope and the associated data.
            let scratch = (SEALED_OVERHEAD + content.len() + 41 + context.len()) as u64;
            self.admitted(
                material.origin,
                false,
                scratch,
                Some(reserve),
                cancellation,
                || {
                    let mut nonce = [0u8; 24];
                    if let Err(issue) = lock(authority).entropy.fill(&mut nonce) {
                        return Ok(Err(EntropyFailure(issue)));
                    }
                    seal(&material.payload, &nonce, content, context).map(Ok)
                },
            )
        })
    }

    /// `open bytes(from:context:using:)`: every authentication failure is
    /// one AuthenticationFailed and publishes no plaintext.
    pub fn open_bytes(
        &self,
        task: TaskId,
        token: ResourceRef,
        envelope: &[u8],
        context: &[u8],
        cancellation: &Cancellation,
    ) -> Keyed<Vec<u8>, SecurityIssue> {
        self.keyed(task, token, Purpose::EncryptionKey, "open", |material| {
            if context.len() > CONTEXT_MAX {
                return Ok(Err(SecurityIssue::TooLarge));
            }
            let origin = material.origin;
            // The plaintext and the associated data.
            let scratch = (envelope.len() + 41 + context.len()) as u64;
            self.admitted(origin, false, scratch, None, cancellation, || {
                open(&material.payload, envelope, context)
            })
        })
    }

    /// `password record(for:entropy:)`: the Secret, then the entropy grant,
    /// then the password length, then both quotas, then the salt, then
    /// Argon2id. The runtime checked its heap before calling.
    pub fn password_record(
        &self,
        task: TaskId,
        token: ResourceRef,
        entropy: Grant,
        cancellation: &Cancellation,
    ) -> Keyed<[u8; 53], SecurityIssue> {
        use SecurityIssue::{EntropyFailure, SecretFailure};
        self.keyed(
            task,
            token,
            Purpose::Secret,
            "password-record",
            |material| {
                if !self.live(entropy, Kind::Entropy) {
                    return Ok(Err(EntropyFailure(EntropyIssue::Denied)));
                }
                if material.payload.len() > PASSWORD_MAX {
                    return Ok(Err(SecurityIssue::TooLarge));
                }
                let Some(authority) = self.shared_authority() else {
                    return Ok(Err(SecretFailure(SecretIssue::Denied)));
                };
                let reserve = Reserve {
                    entropy: entropy.index,
                    bytes: 16,
                    seal: None,
                };
                self.admitted(
                    material.origin,
                    true,
                    PASSWORD_SCRATCH,
                    Some(reserve),
                    cancellation,
                    || {
                        let mut salt = [0u8; 16];
                        if let Err(issue) = lock(authority).entropy.fill(&mut salt) {
                            return Ok(Err(EntropyFailure(issue)));
                        }
                        let verifier = derive_password(&material.payload, &salt)?;
                        let mut record = [0u8; RECORD_LENGTH];
                        record[..4].copy_from_slice(RECORD_MAGIC);
                        record[4] = PROFILE_VERSION;
                        record[5..21].copy_from_slice(&salt);
                        record[21..].copy_from_slice(&*verifier);
                        Ok(Ok(record))
                    },
                )
            },
        )
    }

    /// `verify password(value:against:)`: a wrong password is `perfect
    /// false`; the verifier comparison is constant time.
    pub fn verify_password(
        &self,
        task: TaskId,
        token: ResourceRef,
        record: &[u8],
        cancellation: &Cancellation,
    ) -> Keyed<bool, SecurityIssue> {
        use subtle::ConstantTimeEq;
        self.keyed(
            task,
            token,
            Purpose::Secret,
            "verify-password",
            |material| {
                if material.payload.len() > PASSWORD_MAX {
                    return Ok(Err(SecurityIssue::TooLarge));
                }
                if password_record(record).is_err() {
                    return Err(SecurityFault::Handle(Refusal::Settled));
                }
                let origin = material.origin;
                self.admitted(origin, true, PASSWORD_SCRATCH, None, cancellation, || {
                    let salt: [u8; 16] = exact(&record[5..21]).expect("checked record");
                    let verifier = derive_password(&material.payload, &salt)?;
                    Ok(Ok(bool::from(verifier.ct_eq(&record[21..]))))
                })
            },
        )
    }

    /// `export secret` and the key exports: the resource and its `export`
    /// use, then the export grant's origin and purpose, then both quotas.
    pub fn export_material(
        &self,
        task: TaskId,
        token: ResourceRef,
        purpose: Purpose,
        export: Grant,
        cancellation: &Cancellation,
    ) -> Keyed<Vec<u8>, SecretIssue> {
        let mut inner = None;
        let outer = self.with_material(task, token, purpose, "export", |material| {
            inner = Some(self.export_checked(material, export, cancellation));
            Ok(Ok(()))
        })?;
        match outer {
            Err(issue) => Ok(Err(issue)),
            Ok(()) => inner.expect("export ran"),
        }
    }

    fn export_checked(
        &self,
        material: &Material,
        export: Grant,
        cancellation: &Cancellation,
    ) -> Keyed<Vec<u8>, SecretIssue> {
        let Some(authority) = self
            .shared_authority()
            .filter(|_| self.live(export, Kind::SecretExport))
        else {
            return Ok(Err(SecretIssue::Denied));
        };
        let bytes = material.payload.len() as u64;
        let origin = material.origin;
        {
            let mut table = lock(authority);
            let generation = table.secret(origin).map(|state| state.generation);
            let Some(GrantState::Export(state)) = table.grants.get(&export.index) else {
                return Ok(Err(SecretIssue::Denied));
            };
            if state.from != origin
                || Some(state.from_generation) != generation
                || !state.request.purposes.contains(&material.purpose)
            {
                return Ok(Err(SecretIssue::Denied));
            }
            if state.calls >= state.request.maximum_calls
                || state.bytes + bytes > state.request.maximum_bytes
            {
                return Ok(Err(SecretIssue::QuotaExceeded));
            }
        }
        if let Err(issue) = lock(authority).admit(origin, false, bytes) {
            return Ok(Err(issue));
        }
        if let Some(GrantState::Export(state)) = lock(authority).grants.get_mut(&export.index) {
            state.calls += 1;
            state.bytes += bytes;
        }
        let result = (|| {
            if cancellation.is_cancelled() {
                return Ok(Err(SecretIssue::Cancelled));
            }
            let mut out = Vec::new();
            out.try_reserve_exact(material.payload.len())
                .map_err(|_| SecurityFault::Exhausted)?;
            out.extend_from_slice(&material.payload);
            if !self.origin_active(origin) || !self.live(export, Kind::SecretExport) {
                out.zeroize();
                return Ok(Err(SecretIssue::Denied));
            }
            if cancellation.is_cancelled() {
                out.zeroize();
                return Ok(Err(SecretIssue::Cancelled));
            }
            Ok(Ok(out))
        })();
        lock(authority).settle(origin, false, bytes);
        result
    }

    /// `destroy secret` and the key destroys: admitted after revocation and
    /// cancellation; the payload is wiped and the resource released once.
    pub fn destroy_material(
        &self,
        task: TaskId,
        token: ResourceRef,
        purpose: Purpose,
    ) -> Result<(), SecurityFault> {
        if token.kind() != purpose.kind() {
            return Err(SecurityFault::Handle(Refusal::WrongKind));
        }
        self.resource_lock()?
            .close(token, task)
            .map_err(SecurityFault::Handle)?
            .map(|_| ())
            .map_err(|_| SecurityFault::Handle(Refusal::Settled))
    }

    /// The live handles and retained bytes of a secret grant, for tests and
    /// reports.
    pub fn secret_usage(&self, g: Grant) -> Option<(u64, u64)> {
        let authority = self.shared_authority()?;
        let mut table = lock(authority);
        table
            .secret(g.index)
            .map(|state| (state.live_handles, state.live_bytes))
    }
}

/// The native scratch of a frame over `content` and `context`, or TooLarge.
fn frame_scratch(content: &[u8], context: &[u8]) -> Result<u64, SecurityIssue> {
    if content.len() > MESSAGE_MAX || context.len() > CONTEXT_MAX {
        return Err(SecurityIssue::TooLarge);
    }
    Ok((27 + context.len() + content.len()) as u64)
}

/// A frame built after its call was admitted; exhaustion is a fault.
fn framed(tag: u8, context: &[u8], content: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecurityFault> {
    frame(tag, context, content)
        .map(Zeroizing::new)
        .map_err(|_| SecurityFault::Exhausted)
}

/// The Argon2 workspace and auxiliary scratch of one password call.
const PASSWORD_SCRATCH: u64 = 64 * 1024 * 1024 + 64 * 1024;

/// The AEAD associated data of the RVSB envelope (Design 64 section 4).
fn associated_data(nonce: &[u8; 24], length: u64, context: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(4 + 1 + 24 + 8 + 4 + context.len());
    data.extend_from_slice(SEALED_MAGIC);
    data.push(PROFILE_VERSION);
    data.extend_from_slice(nonce);
    data.extend_from_slice(&length.to_be_bytes());
    data.extend_from_slice(&(context.len() as u32).to_be_bytes());
    data.extend_from_slice(context);
    data
}

/// Seal `content` into an RVSB envelope.
pub(crate) fn seal(
    key: &[u8],
    nonce: &[u8; 24],
    content: &[u8],
    context: &[u8],
) -> Result<Vec<u8>, SecurityFault> {
    use chacha20poly1305::{
        XChaCha20Poly1305,
        aead::{AeadInOut, KeyInit},
    };
    let cipher = XChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| SecurityFault::Handle(Refusal::Settled))?;
    let length = content.len() as u64;
    let mut envelope = Vec::new();
    envelope
        .try_reserve_exact(SEALED_OVERHEAD + content.len())
        .map_err(|_| SecurityFault::Exhausted)?;
    envelope.extend_from_slice(SEALED_MAGIC);
    envelope.push(PROFILE_VERSION);
    envelope.extend_from_slice(nonce);
    envelope.extend_from_slice(&length.to_be_bytes());
    let start = envelope.len();
    envelope.extend_from_slice(content);
    let tag = cipher
        .encrypt_inout_detached(
            nonce.as_slice().try_into().expect("24-byte nonce"),
            &associated_data(nonce, length, context),
            (&mut envelope[start..]).into(),
        )
        .map_err(|_| SecurityFault::Exhausted)?;
    envelope.extend_from_slice(&tag);
    Ok(envelope)
}

/// Open an admitted RVSB envelope; every failure is AuthenticationFailed.
pub(crate) fn open(key: &[u8], envelope: &[u8], context: &[u8]) -> Keyed<Vec<u8>, SecurityIssue> {
    use chacha20poly1305::{
        XChaCha20Poly1305,
        aead::{AeadInOut, KeyInit},
    };
    if sealed_bytes(envelope).is_err() {
        return Err(SecurityFault::Handle(Refusal::Settled));
    }
    let cipher = XChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| SecurityFault::Handle(Refusal::Settled))?;
    let nonce: [u8; 24] = exact(&envelope[5..29]).expect("checked envelope");
    let length = u64::from_be_bytes(exact(&envelope[29..37]).expect("checked envelope"));
    let tag_start = envelope.len() - 16;
    let mut plaintext = Vec::new();
    plaintext
        .try_reserve_exact(tag_start - 37)
        .map_err(|_| SecurityFault::Exhausted)?;
    plaintext.extend_from_slice(&envelope[37..tag_start]);
    let tag: [u8; 16] = exact(&envelope[tag_start..]).expect("checked envelope");
    match cipher.decrypt_inout_detached(
        nonce.as_slice().try_into().expect("24-byte nonce"),
        &associated_data(&nonce, length, context),
        plaintext.as_mut_slice().into(),
        (&tag).into(),
    ) {
        Ok(()) => Ok(Ok(plaintext)),
        Err(_) => {
            plaintext.zeroize();
            Ok(Err(SecurityIssue::AuthenticationFailed))
        }
    }
}

/// Argon2id v=0x13, m=65536 KiB, t=3, p=4, 32 bytes, empty secret and
/// associated data, over a fallibly reserved workspace wiped after use.
pub(crate) fn derive_password(
    password: &[u8],
    salt: &[u8; 16],
) -> Result<Zeroizing<[u8; 32]>, SecurityFault> {
    use argon2::{Algorithm, Argon2, Block, Params, Version};
    const BLOCKS: usize = 65_536;
    let params =
        Params::new(BLOCKS as u32, 3, 4, Some(32)).map_err(|_| SecurityFault::Exhausted)?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut blocks: Vec<Block> = Vec::new();
    blocks
        .try_reserve_exact(BLOCKS)
        .map_err(|_| SecurityFault::Exhausted)?;
    blocks.resize(BLOCKS, Block::new());
    let mut out = Zeroizing::new([0u8; 32]);
    let derived = argon2.hash_password_into_with_memory(password, salt, &mut *out, &mut blocks);
    for block in &mut blocks {
        block.zeroize();
    }
    derived.map_err(|_| SecurityFault::Exhausted)?;
    Ok(out)
}

/// A TOML table's fields, all required and no others.
fn exact_fields(
    name: &str,
    kind: Kind,
    table: &toml::map::Map<String, toml::Value>,
    allowed: &[&str],
) -> Result<(), HostError> {
    let unknown = table.keys().find(|key| !allowed.contains(&key.as_str()));
    let missing = allowed.iter().find(|field| !table.contains_key(**field));
    if let Some(field) = unknown.map(String::as_str).or(missing.copied()) {
        let mut error = HostError::request(
            name,
            field,
            "Use exactly the fields of this grant kind; every field is required.",
        );
        error.fact(rava_source::diagnostic::FactValue::Alternatives {
            namespace: "grant field".into(),
            owner: Some(kind.source().into()),
            names: allowed.iter().map(|field| (*field).into()).collect(),
        });
        return Err(error);
    }
    Ok(())
}

fn counter(
    name: &str,
    table: &toml::map::Map<String, toml::Value>,
    field: &str,
) -> Result<u64, HostError> {
    let value = table.get(field).and_then(|value| value.as_integer());
    value
        .and_then(|value| u64::try_from(value).ok())
        .ok_or_else(|| {
            let mut error = HostError::request(
                name,
                field,
                "Set a non-negative integer that fits an unsigned 64-bit value.",
            );
            error.fact(rava_source::diagnostic::FactValue::Bounds {
                domain: field.into(),
                minimum: Some("0".into()),
                maximum: Some(u64::MAX.to_string()),
                observed: value.map_or_else(|| "not an integer".into(), |value| value.to_string()),
            });
            error
        })
}

fn text<'a>(
    name: &str,
    table: &'a toml::map::Map<String, toml::Value>,
    field: &str,
) -> Result<&'a str, HostError> {
    table
        .get(field)
        .and_then(|value| value.as_str())
        .ok_or_else(|| HostError::request(name, field, "Supply this field as a String."))
}

fn texts(
    name: &str,
    table: &toml::map::Map<String, toml::Value>,
    field: &str,
) -> Result<Vec<String>, HostError> {
    table
        .get(field)
        .and_then(|value| value.as_array())
        .and_then(|values| {
            values
                .iter()
                .map(|value| value.as_str().map(String::from))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| HostError::request(name, field, "List this field's values as Strings."))
}

fn purpose(name: &str, value: &str) -> Result<Purpose, HostError> {
    Purpose::parse(value).ok_or_else(|| {
        let mut error = HostError::request(
            name,
            "purpose",
            "Choose secret, encryption-key, authentication-key or signing-key.",
        );
        error.fact(rava_source::diagnostic::FactValue::Alternatives {
            namespace: "purpose".into(),
            owner: None,
            names: rava_source::security::PURPOSES
                .iter()
                .map(|purpose| (*purpose).into())
                .collect(),
        });
        error
    })
}

fn tables<'a>(
    name: &str,
    table: &'a toml::map::Map<String, toml::Value>,
    field: &str,
) -> Result<Vec<&'a toml::map::Map<String, toml::Value>>, HostError> {
    table
        .get(field)
        .and_then(|value| value.as_array())
        .and_then(|values| {
            values
                .iter()
                .map(|value| value.as_table())
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| HostError::request(name, field, "List this field as an array of tables."))
}

/// One `[grants.<name>]` table of kind `entropy`, `secret` or
/// `secret-export`, checked against the entry's parameter type and the rest
/// of the manifest's grants.
pub(crate) fn manifest_request(
    name: &str,
    ty: &str,
    kind: Kind,
    table: &toml::map::Map<String, toml::Value>,
    grants: &toml::map::Map<String, toml::Value>,
) -> Result<SecurityRequest, HostError> {
    if ty != kind.source() {
        return Err(HostError::grant(
            Some(name),
            ty,
            Some(kind.source()),
            crate::error::GrantState::WrongKind,
        ));
    }
    match kind {
        Kind::Entropy => {
            exact_fields(
                name,
                kind,
                table,
                &["kind", "maximum_bytes", "maximum_calls"],
            )?;
            Ok(SecurityRequest::Entropy(EntropyRequest {
                name: name.into(),
                maximum_bytes: counter(name, table, "maximum_bytes")?,
                maximum_calls: counter(name, table, "maximum_calls")?,
            }))
        }
        Kind::Secret => {
            let request = secret_request(name, table)?;
            check_credentials(&request, grants)?;
            Ok(SecurityRequest::Secret(request))
        }
        Kind::SecretExport => {
            exact_fields(
                name,
                kind,
                table,
                &["kind", "from", "purposes", "maximum_bytes", "maximum_calls"],
            )?;
            let from = text(name, table, "from")?;
            let declared = grants
                .get(from)
                .and_then(|value| value.as_table())
                .and_then(|table| table.get("kind"))
                .and_then(|kind| kind.as_str());
            if declared != Some("secret") {
                return Err(HostError::request(
                    name,
                    "from",
                    "Name a secret grant declared in this manifest.",
                ));
            }
            let request = SecretExportRequest {
                name: name.into(),
                from: from.into(),
                purposes: texts(name, table, "purposes")?
                    .iter()
                    .map(|value| purpose(name, value))
                    .collect::<Result<_, _>>()?,
                maximum_bytes: counter(name, table, "maximum_bytes")?,
                maximum_calls: counter(name, table, "maximum_calls")?,
            };
            request.validate()?;
            Ok(SecurityRequest::Export(request))
        }
        _ => unreachable!("only Security kinds"),
    }
}

/// The secret request one `[grants.<name>] kind = "secret"` table declares.
pub(crate) fn secret_request(
    name: &str,
    table: &toml::map::Map<String, toml::Value>,
) -> Result<SecretRequest, HostError> {
    exact_fields(
        name,
        Kind::Secret,
        table,
        &[
            "kind",
            "slots",
            "create",
            "maximum_live_handles",
            "maximum_live_bytes",
            "maximum_operations",
            "maximum_password_operations",
            "maximum_in_flight",
        ],
    )?;
    let slots = tables(name, table, "slots")?
        .into_iter()
        .map(|slot| {
            let allowed = ["name", "purpose", "credential_env", "encoding", "uses"];
            if let Some(field) = slot
                .keys()
                .find(|key| !allowed.contains(&key.as_str()))
                .map(String::as_str)
                .or(allowed
                    .iter()
                    .find(|field| !slot.contains_key(**field))
                    .copied())
            {
                return Err(HostError::request(
                    name,
                    field,
                    "Give each slot exactly name, purpose, credential_env, encoding and uses.",
                ));
            }
            Ok(SecretSlot {
                name: text(name, slot, "name")?.into(),
                purpose: purpose(name, text(name, slot, "purpose")?)?,
                credential_env: text(name, slot, "credential_env")?.into(),
                encoding: match text(name, slot, "encoding")? {
                    "utf8" => Encoding::Utf8,
                    "base64" => Encoding::Base64,
                    _ => {
                        return Err(HostError::request(
                            name,
                            "encoding",
                            "Choose utf8 or base64.",
                        ));
                    }
                },
                uses: texts(name, slot, "uses")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let create = tables(name, table, "create")?
        .into_iter()
        .map(|record| {
            if record.len() != 2 || !record.contains_key("purpose") || !record.contains_key("uses")
            {
                return Err(HostError::request(
                    name,
                    "create",
                    "Give each create record exactly purpose and uses.",
                ));
            }
            Ok(CreateRecord {
                purpose: purpose(name, text(name, record, "purpose")?)?,
                uses: texts(name, record, "uses")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let request = SecretRequest {
        name: name.into(),
        slots,
        create,
        maximum_live_handles: counter(name, table, "maximum_live_handles")?,
        maximum_live_bytes: counter(name, table, "maximum_live_bytes")?,
        maximum_operations: counter(name, table, "maximum_operations")?,
        maximum_password_operations: counter(name, table, "maximum_password_operations")?,
        maximum_in_flight: counter(name, table, "maximum_in_flight")?,
    };
    request.validate()?;
    Ok(request)
}

/// Design 64 section 3: a key's variable is never a provider credential or
/// another purpose's slot in the same manifest, and no slot's variable is
/// selected by an environment grant.
fn check_credentials(
    request: &SecretRequest,
    grants: &toml::map::Map<String, toml::Value>,
) -> Result<(), HostError> {
    for (other, table) in grants
        .iter()
        .filter_map(|(other, value)| Some((other, value.as_table()?)))
    {
        let kind = table.get("kind").and_then(|kind| kind.as_str());
        for slot in &request.slots {
            let conflict = match kind {
                Some("provider") => {
                    slot.purpose.is_key()
                        && table.get("credential_env").and_then(|value| value.as_str())
                            == Some(slot.credential_env.as_str())
                }
                Some("environment") => table
                    .get("names")
                    .and_then(|names| names.as_array())
                    .is_some_and(|names| {
                        names
                            .iter()
                            .any(|name| name.as_str() == Some(slot.credential_env.as_str()))
                    }),
                Some("http-client") => table
                    .get("credential_envs")
                    .and_then(|names| names.as_array())
                    .is_some_and(|names| {
                        names
                            .iter()
                            .any(|name| name.as_str() == Some(slot.credential_env.as_str()))
                    }),
                Some("secret") if other != &request.name => {
                    secret_request(other, table).is_ok_and(|other| {
                        other.slots.iter().any(|candidate| {
                            candidate.credential_env == slot.credential_env
                                && candidate.purpose != slot.purpose
                                && (candidate.purpose.is_key() || slot.purpose.is_key())
                        })
                    })
                }
                _ => false,
            };
            if conflict {
                return Err(HostError::request(
                    &request.name,
                    "credential_env",
                    "A slot's environment variable cannot be selected by an environment grant or be an HTTP client credential, and a key's cannot be a provider credential or another purpose's slot.",
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
