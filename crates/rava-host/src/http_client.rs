//! The HTTP client behind `Rava.HttpClient`: one attempt per call, routing and framing owned by
//! the host, every check that needs no network made before any lookup, each resolved address
//! classified and pinned, TLS always verified, and credentials added only where their origin,
//! method and path all match.
use crate::{
    EffectiveWait, Grant, Host, HostError, Kind, Persistence, Request,
    extensions::{
        self, CloseFailure, DirectionPermit, GrantRef, ResourceDriver, ResourceRef,
        ResourceReservation, Settlement, TaskId,
    },
    files,
    http_policy::{
        HttpActions, HttpPolicy, Method, Origin, Origins, Protected, Scheme, TlsTrust, path_within,
    },
    io::{ByteDriver, DomainValue, FlushStop, IoStop, ReadStop, Waiting, WriteStop},
    ledger::{Ledgers, Reservation},
    narrowing::NarrowingIssue,
    providers::Secret,
    transport::{Cancellation, Executor, Resolver, SystemResolver},
};
use reqwest::header::HeaderValue;
mod body;
mod connection;
pub mod cookies;
pub mod exchange;
#[cfg(test)]
mod transport_tests;
pub use body::WireMetadata;
use connection::{Client, RequestBuilder};
use std::{
    collections::VecDeque,
    net::{IpAddr, SocketAddr},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::Waker,
    time::{Duration, Instant},
};

/// A request as a program builds it; the host adds `Host`, framing and any credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
}

/// A response with its body read into memory. Header values stay bytes, because servers may
/// send octets a header value type would refuse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpIssue {
    Denied,
    OriginNotGranted,
    SchemeNotGranted,
    PortNotGranted,
    MethodNotGranted,
    PathNotGranted,
    ActionNotGranted,
    ProtectedDestination,
    CredentialInUrl,
    ReservedHeader,
    UploadTooLarge,
    IncompleteUpload,
    AddressRefused,
    Unavailable,
    TlsFailure,
    InvalidResponse,
    ResponseTooLarge,
    HeadersTooLarge,
    UnsupportedScope,
    UnsupportedWait,
    DeadlineExceeded,
    Cancelled,
    Busy,
    UnsupportedEncoding,
    ProxyRefused,
}

/// Whether the request may have reached the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Commitment {
    NotSubmitted,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpFailure {
    pub issue: HttpIssue,
    pub commitment: Commitment,
}
impl HttpFailure {
    fn before(issue: HttpIssue) -> Self {
        Self {
            issue,
            commitment: Commitment::NotSubmitted,
        }
    }
}

/// The live bounds of the `local-v1` profile, beside each grant's own limits.
const MAXIMUM_HEADER_BYTES: usize = 64 * 1024;
const MAXIMUM_HEADER_FIELDS: usize = 256;
const DNS_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MAXIMUM_ADDRESSES: usize = 64;

/// Headers the host owns: a request may not set them.
const RESERVED_HEADERS: [&str; 8] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "trailer",
    "expect",
];

/// One installed HTTP client grant.
pub(crate) struct HttpGrantState {
    pub policy: HttpPolicy,
    pool: Mutex<connection::Pool>,
    connections: Arc<tokio::sync::Semaphore>,
    proxy_credential: Option<Arc<Secret>>,
    live: Vec<Arc<AtomicBool>>,
    revoked: Cancellation,
    watching: AtomicBool,
    /// Each credential's value, in the policy's order; read once at launch and shared with
    /// the grant's narrowings.
    credentials: Vec<Arc<Secret>>,
    /// The PEM roots of a private trust, read once at launch.
    roots: Option<Vec<Vec<u8>>>,
    /// The upload and download totals: the policy's own, then each narrowing's.
    uploads: Ledgers,
    downloads: Ledgers,
    /// This grant's active and waiting requests; changed only under the launch's slot lock.
    active: AtomicUsize,
    pending: AtomicUsize,
}

/// The launch's request slots across all HTTP grants: requests running, and requests waiting
/// for one to finish.
#[derive(Default)]
struct Slots {
    counts: Mutex<(usize, usize)>,
    freed: Condvar,
}

/// All HTTP grants of a host, and its task hosts, share the launch's protected destinations,
/// request slots, resolver and executor.
#[derive(Clone, Default)]
pub(crate) struct HttpClients {
    pub grants: std::collections::BTreeMap<usize, Arc<HttpGrantState>>,
    pub protected: Arc<Protected>,
    slots: Arc<Slots>,
    executor: Arc<OnceLock<Result<Executor, ()>>>,
    resolver: Arc<OnceLock<Arc<dyn Resolver>>>,
}
impl std::fmt::Debug for HttpClients {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpClients")
            .field("grants", &self.grants.len())
            .finish_non_exhaustive()
    }
}

impl Host {
    /// Install an HTTP client grant: credentials are read from their environment variables and
    /// a private trust from its PEM file, once.
    pub fn http_grant(&mut self, name: &str, policy: HttpPolicy) -> Result<Grant, HostError> {
        self.http_grant_with(name, policy, |variable| std::env::var(variable).ok())
    }

    fn http_grant_with(
        &mut self,
        name: &str,
        policy: HttpPolicy,
        environment: impl Fn(&str) -> Option<String>,
    ) -> Result<Grant, HostError> {
        if !policy.transport.valid() {
            return Err(HostError::request(
                name,
                "transport",
                "Supply positive bounded transport limits and an explicit proxy scope.",
            ));
        }
        let proxy_credential = if let Some(variable) = policy
            .transport
            .proxy
            .as_ref()
            .and_then(|p| p.credential_env.as_ref())
        {
            if self.environment_selects(variable) || self.secret_slot_variables().contains(variable)
            {
                return Err(HostError::request(
                    name,
                    "transport.proxy.credential_env",
                    "Keep the proxy credential exclusive to the HTTP transport.",
                ));
            }
            let value=environment(variable).filter(|value| !value.is_empty() && value.len()<=8192 && HeaderValue::from_str(value).is_ok()).ok_or_else(||HostError::request(name,"transport.proxy.credential_env","Supply the proxy authorization value in its selected environment variable."))?;
            Some(Arc::new(Secret::new(value)))
        } else {
            None
        };
        let connection_maximum = policy.transport.connections;
        let mut credentials = Vec::with_capacity(policy.credentials.len());
        for credential in &policy.credentials {
            if self.environment_selects(&credential.credential_env) {
                return Err(HostError::request(
                    name,
                    "credentials",
                    "An environment grant selects this credential's variable; a credential's value never reaches the program.",
                ));
            }
            if self
                .secret_slot_variables()
                .contains(&credential.credential_env)
            {
                return Err(HostError::request(
                    name,
                    "credentials",
                    "A secret slot reads this credential's variable; a credential's value never reaches the program.",
                ));
            }
            let value = environment(&credential.credential_env).ok_or_else(|| {
                HostError::request(
                    name,
                    "credentials",
                    "Set the credential's environment variable before the launch, or remove the credential.",
                )
            })?;
            credentials.push(Arc::new(Secret::new(format!(
                "{}{value}",
                credential.prefix
            ))));
        }
        let roots = match &policy.tls_trust {
            TlsTrust::Public => None,
            TlsTrust::Certificates(path) => {
                let text = std::fs::read(path).map_err(|_| {
                    HostError::request(
                        name,
                        "tls_trust",
                        "Name a readable PEM file of CA certificates.",
                    )
                })?;
                let certificates = reqwest::Certificate::from_pem_bundle(&text).map_err(|_| {
                    HostError::request(
                        name,
                        "tls_trust",
                        "The file holds no valid PEM certificate.",
                    )
                })?;
                if certificates.is_empty() {
                    return Err(HostError::request(
                        name,
                        "tls_trust",
                        "The file holds no valid PEM certificate.",
                    ));
                }
                Some(vec![text])
            }
        };
        let grant = self.grant_entry(Request {
            file_policy: None,
            provider: None,
            name: name.to_owned(),
            kind: Kind::HttpClient,
            root: None,
            // The grant's bounds live in its policy; the entry's maximum is unused.
            maximum: 1,
            persistence: Persistence::Accepted,
        })?;
        let (policy_upload, policy_download) =
            (policy.limits.upload_total, policy.limits.download_total);
        self.http.grants.insert(
            grant.index,
            Arc::new(HttpGrantState {
                policy,
                pool: Mutex::default(),
                connections: Arc::new(tokio::sync::Semaphore::new(connection_maximum)),
                proxy_credential,
                live: self.entry(grant, Kind::HttpClient)?.lineage.clone(),
                revoked: Cancellation::default(),
                watching: AtomicBool::new(false),
                credentials,
                roots,
                uploads: total(policy_upload),
                downloads: total(policy_download),
                active: AtomicUsize::new(0),
                pending: AtomicUsize::new(0),
            }),
        );
        Ok(grant)
    }

    /// Whether an active environment grant selects `variable`.
    pub(crate) fn environment_selects(&self, variable: &str) -> bool {
        self.environments.iter().any(|(index, snapshot)| {
            self.entries
                .get(*index)
                .is_some_and(|entry| entry.active.load(Ordering::Acquire))
                && snapshot.request.names.iter().any(|name| name == variable)
        })
    }

    /// The credential variables of the active HTTP client grants.
    pub(crate) fn http_credential_names(&self) -> impl Iterator<Item = &String> {
        self.http
            .grants
            .iter()
            .filter(|(index, _)| {
                self.entries
                    .get(**index)
                    .is_some_and(|entry| entry.active.load(Ordering::Acquire))
            })
            .flat_map(|(_, state)| {
                state
                    .policy
                    .credentials
                    .iter()
                    .map(|credential| &credential.credential_env)
                    .chain(
                        state
                            .policy
                            .transport
                            .proxy
                            .iter()
                            .filter_map(|p| p.credential_env.as_ref()),
                    )
            })
    }

    /// The launch policy's own protected destinations, beside the pinned table.
    pub fn protect_destinations(&mut self, protected: Protected) {
        self.http.protected = Arc::new(protected);
    }

    /// `send request`: one attempt, the response buffered within the grant's bound.
    pub fn http_send(
        &self,
        grant: Grant,
        request: HttpRequest,
        deadline: Instant,
        cancellation: Cancellation,
    ) -> Result<HttpResponse, HttpFailure> {
        self.http_send_detailed(grant, request, deadline, cancellation, None, None)
            .map(|(response, _)| response)
    }

    fn http_send_detailed(
        &self,
        grant: Grant,
        request: HttpRequest,
        deadline: Instant,
        cancellation: Cancellation,
        maximum: Option<usize>,
        decompress: Option<bool>,
    ) -> Result<(HttpResponse, WireMetadata), HttpFailure> {
        let started = self.http_start(
            grant,
            &request,
            request.body.len() as u64,
            deadline,
            &cancellation,
        )?;
        let Started {
            state,
            planned,
            admission,
            executor,
            resolver,
            protected,
            upload: reservation,
        } = started;
        let upload = request.body.len() as u64;
        let result = executor
            .run_task(async move {
                let _admission = admission;
                let dispatched = AtomicBool::new(false);
                let work = async {
                    let client = connect(
                        &state,
                        &protected,
                        resolver.as_ref(),
                        &planned,
                        deadline,
                        true,
                    )
                    .await?;
                    let builder =
                        prepare(&client, &state, &planned, request.method, &request.headers)?
                            .body(request.body).decompress(decompress.unwrap_or(state.policy.transport.decompress));
                    let mut response = submit(builder, &dispatched).await?;
                    let headers = received_headers(&response)?;
                    let status = response.status().as_u16();
                    let maximum = maximum.map(|m| m.checked_sub(exchange::header_bytes(&headers)).ok_or(HttpIssue::ResponseTooLarge)).transpose()?;
                    let body = if state.policy.actions.receive_body {
                        buffered(&mut response, &state, maximum).await?
                    } else {
                        Vec::new()
                    };
                    Ok((HttpResponse {status, headers, body}, response.metadata()))
                };
                let checked = async {tokio::select! {biased; _=state.revoked.cancelled()=>Err(HttpIssue::Denied), result=work=>result}};
                guarded(checked, deadline, &cancellation, &dispatched).await
            })
            .unwrap_or(Err(HttpFailure {
                issue: HttpIssue::Unavailable,
                commitment: Commitment::Unknown,
            }));
        settle_upload(reservation, upload, &result);
        result
    }

    /// The common start of every request: the grant, the checks that need no network, the
    /// upload total reserved for `upload` bytes, and a slot.
    fn http_start(
        &self,
        grant: Grant,
        request: &HttpRequest,
        upload: u64,
        deadline: Instant,
        cancellation: &Cancellation,
    ) -> Result<Started<'_>, HttpFailure> {
        use HttpIssue::*;
        if self.entry(grant, Kind::HttpClient).is_err() {
            return Err(HttpFailure::before(Denied));
        }
        let state = self
            .http
            .grants
            .get(&grant.index)
            .cloned()
            .ok_or_else(|| HttpFailure::before(Denied))?;
        if cancellation.is_cancelled() {
            return Err(HttpFailure::before(Cancelled));
        }
        if deadline <= Instant::now() {
            return Err(HttpFailure::before(DeadlineExceeded));
        }
        let planned = plan(&state, &self.http.protected, request)?;
        let reservation = reserve_upload(&state, upload)?;
        let admission = admit(&self.http.slots, &state, deadline, cancellation)?;
        let executor = self
            .http
            .executor
            .get_or_init(Executor::start)
            .as_ref()
            .map_err(|_| HttpFailure::before(Unavailable))?;
        watch_revocation(&state, executor);
        let resolver = self
            .http
            .resolver
            .get_or_init(|| Arc::new(SystemResolver::default()))
            .clone();
        Ok(Started {
            state,
            planned,
            admission,
            executor,
            resolver,
            protected: self.http.protected.clone(),
            upload: reservation,
        })
    }
}

fn watch_revocation(state: &Arc<HttpGrantState>, executor: &Executor) {
    if state.watching.swap(true, Ordering::AcqRel) {
        return;
    }
    let weak = Arc::downgrade(state);
    executor.spawn(async move {
        loop {
            let Some(state) = weak.upgrade() else {
                return;
            };
            if state.live.iter().any(|flag| !flag.load(Ordering::Acquire)) {
                state.revoked.cancel();
                if let Ok(mut pool) = state.pool.lock() {
                    pool.clear();
                }
                return;
            }
            drop(state);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
}

/// What `http_start` established for one request.
struct Started<'a> {
    state: Arc<HttpGrantState>,
    planned: Planned,
    admission: Admitted,
    executor: &'a Executor,
    resolver: Arc<dyn Resolver>,
    protected: Arc<Protected>,
    /// The request body's bytes, reserved on every upload total.
    upload: Reservation,
}

/// A root grant's total as a one-ledger chain, or no chain when the policy sets none.
fn total(limit: Option<u64>) -> Ledgers {
    limit
        .and_then(|limit| Ledgers::default().with_total(limit, None))
        .unwrap_or_default()
}

/// Reserve `bytes` on every upload total of the grant, or refuse the whole request.
fn reserve_upload(state: &HttpGrantState, bytes: u64) -> Result<Reservation, HttpFailure> {
    let reservation = state.uploads.reserve(bytes);
    if reservation.remaining() < bytes {
        return Err(HttpFailure::before(HttpIssue::UploadTooLarge));
    }
    Ok(reservation)
}

/// Bytes that may have left are spent; a request that never reached the server gives its
/// reservation back.
fn settle_upload<T>(mut reservation: Reservation, bytes: u64, result: &Result<T, HttpFailure>) {
    if !matches!(
        result,
        Err(HttpFailure {
            commitment: Commitment::NotSubmitted,
            ..
        })
    ) {
        reservation.commit(bytes);
    }
}

/// A request's slot, given back when the request ends however it ends.
struct Admitted {
    slots: Arc<Slots>,
    state: Arc<HttpGrantState>,
}
impl Drop for Admitted {
    fn drop(&mut self) {
        let mut counts = self.slots.counts.lock().unwrap_or_else(|e| e.into_inner());
        counts.0 -= 1;
        self.state.active.fetch_sub(1, Ordering::AcqRel);
        drop(counts);
        self.slots.freed.notify_all();
    }
}

/// Take a slot within the launch's bounds and the grant's own. A request that finds none waits
/// while fewer than the pending bound are waiting, until a slot frees, its deadline passes or it
/// is cancelled; past the pending bound it is `Busy` at once.
fn admit(
    slots: &Arc<Slots>,
    state: &Arc<HttpGrantState>,
    deadline: Instant,
    cancellation: &Cancellation,
) -> Result<Admitted, HttpFailure> {
    use crate::http_policy::{PROFILE_ACTIVE_REQUESTS, PROFILE_PENDING_REQUESTS};
    let limits = &state.policy.limits;
    let active_limit = limits.active.unwrap_or(PROFILE_ACTIVE_REQUESTS) as usize;
    let pending_limit = limits.pending.unwrap_or(PROFILE_PENDING_REQUESTS) as usize;
    let mut counts = slots.counts.lock().unwrap_or_else(|e| e.into_inner());
    let mut waiting = false;
    let outcome = loop {
        let grant_active = state.active.load(Ordering::Acquire);
        if counts.0 < PROFILE_ACTIVE_REQUESTS as usize && grant_active < active_limit {
            counts.0 += 1;
            state.active.fetch_add(1, Ordering::AcqRel);
            break Ok(());
        }
        if !waiting {
            if counts.1 >= PROFILE_PENDING_REQUESTS as usize
                || state.pending.load(Ordering::Acquire) >= pending_limit
            {
                return Err(HttpFailure::before(HttpIssue::Busy));
            }
            counts.1 += 1;
            state.pending.fetch_add(1, Ordering::AcqRel);
            waiting = true;
        }
        if state.live.iter().any(|flag| !flag.load(Ordering::Acquire)) {
            break Err(HttpIssue::Denied);
        }
        if cancellation.is_cancelled() {
            break Err(HttpIssue::Cancelled);
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break Err(HttpIssue::DeadlineExceeded);
        };
        // Cancellation has no condition variable of its own, so a waiting request looks again
        // at least every 50 ms.
        counts = slots
            .freed
            .wait_timeout(counts, remaining.min(Duration::from_millis(50)))
            .unwrap_or_else(|e| e.into_inner())
            .0;
    };
    if waiting {
        counts.1 -= 1;
        state.pending.fetch_sub(1, Ordering::AcqRel);
    }
    drop(counts);
    outcome.map_err(HttpFailure::before)?;
    Ok(Admitted {
        slots: slots.clone(),
        state: state.clone(),
    })
}

/// What the checks before any network work established about a request.
struct Planned {
    url: url::Url,
    origin: Origin,
    host: String,
    credential: Option<(String, usize)>,
}

/// Every check that needs no network: the URL, the scheme, origin, port, method, path and
/// action, a protected name, and the headers the host owns. An ungranted host costs no lookup.
fn plan(
    state: &HttpGrantState,
    protected: &Protected,
    request: &HttpRequest,
) -> Result<Planned, HttpFailure> {
    use HttpIssue::*;
    let url = url::Url::parse(&request.url).map_err(|_| HttpFailure::before(Denied))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(HttpFailure::before(CredentialInUrl));
    }
    let scheme =
        Scheme::parse(url.scheme()).ok_or_else(|| HttpFailure::before(SchemeNotGranted))?;
    let host = match url.host().ok_or_else(|| HttpFailure::before(Denied))? {
        url::Host::Domain(name) => name.to_ascii_lowercase(),
        url::Host::Ipv4(address) => address.to_string(),
        url::Host::Ipv6(address) => format!("[{address}]"),
    };
    let port = url
        .port_or_known_default()
        .ok_or_else(|| HttpFailure::before(PortNotGranted))?;
    let origin = Origin {
        scheme,
        host: host.clone(),
        port,
    };
    let policy = &state.policy;
    policy
        .allows(&origin, request.method, url.path())
        .map_err(|refusal| HttpFailure::before(refused(refusal)))?;
    if !policy.actions.request || (!request.body.is_empty() && !policy.actions.send_body) {
        return Err(HttpFailure::before(ActionNotGranted));
    }
    if protected.name(&host) {
        return Err(HttpFailure::before(ProtectedDestination));
    }
    let credential = policy
        .credentials
        .iter()
        .position(|credential| {
            credential.origin == origin
                && credential
                    .methods
                    .as_ref()
                    .is_none_or(|methods| methods.contains(&request.method))
                && credential.paths.as_ref().is_none_or(|paths| {
                    paths
                        .iter()
                        .any(|prefix| crate::http_policy::path_within(url.path(), prefix))
                })
        })
        .map(|index| (policy.credentials[index].header.clone(), index));
    let credential_headers: Vec<&str> = policy
        .credentials
        .iter()
        .filter(|credential| credential.origin == origin)
        .map(|credential| credential.header.as_str())
        .collect();
    let mut header_bytes = 0usize;
    for (name, value) in &request.headers {
        let lower = name.to_ascii_lowercase();
        if RESERVED_HEADERS.contains(&lower.as_str())
            || lower.starts_with("proxy-")
            || credential_headers.contains(&lower.as_str())
        {
            return Err(HttpFailure::before(ReservedHeader));
        }
        header_bytes = header_bytes.saturating_add(name.len() + value.len() + 4);
    }
    if header_bytes > MAXIMUM_HEADER_BYTES || request.headers.len() > MAXIMUM_HEADER_FIELDS {
        return Err(HttpFailure::before(HeadersTooLarge));
    }
    Ok(Planned {
        url,
        origin,
        host,
        credential,
    })
}

fn refused(refusal: crate::http_policy::HttpRefusal) -> HttpIssue {
    use crate::http_policy::HttpRefusal as R;
    match refusal {
        R::SchemeNotGranted => HttpIssue::SchemeNotGranted,
        R::OriginNotGranted => HttpIssue::OriginNotGranted,
        R::PortNotGranted => HttpIssue::PortNotGranted,
        R::MethodNotGranted => HttpIssue::MethodNotGranted,
        R::PathNotGranted => HttpIssue::PathNotGranted,
        R::ActionNotGranted => HttpIssue::ActionNotGranted,
        R::ProtectedDestination => HttpIssue::ProtectedDestination,
        R::CredentialInUrl => HttpIssue::CredentialInUrl,
        R::ReservedHeader => HttpIssue::ReservedHeader,
        R::AddressRefused => HttpIssue::AddressRefused,
    }
}

/// Run one stage of a request under its deadline and cancellation. The commitment is
/// `Unknown` once any byte of the request may have left.
async fn guarded<T>(
    work: impl std::future::Future<Output = Result<T, HttpIssue>>,
    deadline: Instant,
    cancellation: &Cancellation,
    dispatched: &AtomicBool,
) -> Result<T, HttpFailure> {
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(HttpIssue::Cancelled),
        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => Err(HttpIssue::DeadlineExceeded),
        result = work => result,
    };
    result.map_err(|issue| HttpFailure {
        issue,
        commitment: if dispatched.load(Ordering::Acquire) {
            Commitment::Unknown
        } else {
            Commitment::NotSubmitted
        },
    })
}

/// Resolve the host once, refuse the request if any answer is protected or outside the grant's
/// addresses, and build a client that connects only to those answers, so a second answer
/// cannot redirect it. `whole` bounds the whole exchange by the deadline; a streamed exchange
/// is bounded by each read's own wait instead.
async fn connect(
    state: &HttpGrantState,
    protected: &Protected,
    resolver: &dyn Resolver,
    planned: &Planned,
    deadline: Instant,
    _whole: bool,
) -> Result<Client, HttpIssue> {
    use HttpIssue::*;
    let policy = &state.policy;
    let bare_host = planned
        .host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let addresses: Vec<SocketAddr> = match bare_host.parse::<IpAddr>() {
        Ok(address) => vec![SocketAddr::new(address, planned.origin.port)],
        Err(_) => tokio::time::timeout(
            DNS_TIMEOUT,
            resolver.resolve(bare_host.clone(), planned.origin.port, MAXIMUM_ADDRESSES),
        )
        .await
        .map_err(|_| DeadlineExceeded)?
        .map_err(|_| Unavailable)?,
    };
    if addresses.is_empty() || addresses.len() > MAXIMUM_ADDRESSES {
        return Err(Unavailable);
    }
    if addresses
        .iter()
        .any(|address| protected.address(address.ip()))
    {
        return Err(ProtectedDestination);
    }
    if addresses.iter().any(|address| {
        address.port() != planned.origin.port || !policy.allows_address(address.ip())
    }) {
        return Err(AddressRefused);
    }
    if deadline <= Instant::now() {
        return Err(DeadlineExceeded);
    }
    let proxies = if let Some(proxy) = &policy.transport.proxy {
        let host = proxy.origin.host.trim_matches(['[', ']']).to_owned();
        if protected.name(&host) {
            return Err(ProtectedDestination);
        }
        let addresses = match host.parse::<IpAddr>() {
            Ok(address) => vec![SocketAddr::new(address, proxy.origin.port)],
            Err(_) => tokio::time::timeout(
                DNS_TIMEOUT,
                resolver.resolve(host, proxy.origin.port, MAXIMUM_ADDRESSES),
            )
            .await
            .map_err(|_| DeadlineExceeded)?
            .map_err(|_| Unavailable)?,
        };
        if addresses.is_empty() || addresses.len() > MAXIMUM_ADDRESSES {
            return Err(Unavailable);
        }
        if addresses.iter().any(|a| protected.address(a.ip())) {
            return Err(ProtectedDestination);
        }
        if addresses
            .iter()
            .any(|a| a.port() != proxy.origin.port || !proxy.allows_address(a.ip()))
        {
            return Err(AddressRefused);
        }
        addresses
    } else {
        vec![]
    };
    connection::client(state, planned, addresses, proxies)
}

/// The request line and headers, with the credential added where its origin, method and path
/// all match; the value is marked sensitive so it is never logged.
fn prepare(
    client: &Client,
    state: &HttpGrantState,
    planned: &Planned,
    method: Method,
    headers: &[(String, Vec<u8>)],
) -> Result<RequestBuilder, HttpIssue> {
    use HttpIssue::*;
    let method = reqwest::Method::from_bytes(method.name().as_bytes()).map_err(|_| Denied)?;
    let mut http = client.request(method, planned.url.clone());
    for (name, value) in headers {
        let value = HeaderValue::from_bytes(value).map_err(|_| ReservedHeader)?;
        http = http.header(name.as_str(), value);
    }
    if let Some((header, index)) = &planned.credential {
        let secret = state.credentials.get(*index).ok_or(Denied)?;
        let mut value = HeaderValue::from_str(secret.expose()).map_err(|_| Denied)?;
        value.set_sensitive(true);
        http = http.header(header.as_str(), value);
    }
    Ok(http)
}

/// Send the request and wait for the response head. A failure to connect or to complete the
/// TLS handshake means nothing reached the server.
async fn submit(
    builder: RequestBuilder,
    dispatched: &AtomicBool,
) -> Result<body::Response, HttpIssue> {
    builder.send(dispatched).await
}

/// The response's header fields within the profile's bounds.
fn received_headers(response: &body::Response) -> Result<Vec<(String, Vec<u8>)>, HttpIssue> {
    let mut headers = Vec::new();
    let mut header_bytes = 0usize;
    for (name, value) in response.headers() {
        header_bytes = header_bytes.saturating_add(name.as_str().len() + value.len() + 4);
        if header_bytes > MAXIMUM_HEADER_BYTES || headers.len() >= MAXIMUM_HEADER_FIELDS {
            return Err(HttpIssue::HeadersTooLarge);
        }
        headers.push((name.as_str().to_owned(), value.as_bytes().to_vec()));
    }
    Ok(headers)
}

/// Charge `bytes` received to every download total of the grant.
fn charge_download(state: &HttpGrantState, bytes: usize) -> Result<(), HttpIssue> {
    if state.downloads.charge(bytes as u64) {
        Ok(())
    } else {
        Err(HttpIssue::ResponseTooLarge)
    }
}

fn body_error(error: HttpIssue) -> HttpIssue {
    error
}

/// Read a whole body within the grant's buffered bound and its download total.
async fn buffered(
    response: &mut body::Response,
    state: &HttpGrantState,
    maximum: Option<usize>,
) -> Result<Vec<u8>, HttpIssue> {
    let bound = state
        .policy
        .limits
        .buffered_response
        .unwrap_or(crate::http_policy::PROFILE_BUFFERED_RESPONSE_BYTES) as usize;
    let bound = maximum.map_or(bound, |m| m.min(bound));
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(body_error)? {
        if body.len().saturating_add(chunk.len()) > bound {
            return Err(HttpIssue::ResponseTooLarge);
        }
        charge_download(state, chunk.len())?;
        body.try_reserve(chunk.len())
            .map_err(|_| HttpIssue::ResponseTooLarge)?;
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A TLS failure anywhere in the error's chain: a failed handshake or an unverified name.
fn tls_error(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = source {
        if current.downcast_ref::<rustls::Error>().is_some() {
            return true;
        }
        // An I/O error's `source` skips the error it wraps, and the connector wraps the TLS
        // stream's I/O error in another, so the wrapped error is read next instead.
        source = match current
            .downcast_ref::<std::io::Error>()
            .and_then(|io| io.get_ref())
        {
            Some(inner) => Some(inner as &(dyn std::error::Error + 'static)),
            None => current.source(),
        };
    }
    false
}

/// `redirect target`: where a 3xx response points, resolved against the request's URL. A
/// redirect is never followed by the host; following one is a new request.
pub fn redirect_target(status: u16, headers: &[(String, Vec<u8>)], from: &str) -> Option<String> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("location"))
        .and_then(|(_, value)| std::str::from_utf8(value).ok())?;
    let base = url::Url::parse(from).ok()?;
    base.join(location.trim()).ok().map(String::from)
}

/// A streamed response: its status and headers, and a reader for its body.
#[derive(Debug)]
pub struct StreamedHead {
    pub status: u16,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: ResourceRef,
}

/// The largest piece of a body a read returns, and how much may wait between the network and
/// the program in each direction.
const STREAM_CHUNK: usize = 64 * 1024;
const QUEUED_BYTES: usize = 4 * STREAM_CHUNK;

/// A body moving between the program's thread and the executor.
#[derive(Default)]
struct BodyQueue {
    state: Mutex<Queue>,
    /// Wakes the program's side.
    changed: Condvar,
    /// Wakes a response pump waiting for room.
    room: tokio::sync::Notify,
}

#[derive(Default)]
struct Queue {
    chunks: VecDeque<Vec<u8>>,
    queued: usize,
    /// How the network side ended: the body's end, or the failure that stopped it.
    end: Option<Result<(), HttpIssue>>,
    /// The program's side closed or abandoned the stream.
    closed: bool,
    /// An upload's body is complete.
    finished: bool,
    /// The transport waiting for an upload's next piece.
    waker: Option<Waker>,
}

impl BodyQueue {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The program's side is done with the stream: queued bytes are discarded and the network
    /// side stops at its next step.
    fn close(&self) {
        let mut queue = self.lock();
        queue.closed = true;
        queue.chunks.clear();
        queue.queued = 0;
        let waker = queue.waker.take();
        drop(queue);
        self.changed.notify_all();
        self.room.notify_one();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

fn http_stop(issue: HttpIssue) -> IoStop {
    IoStop::Domain(DomainValue::Http(issue))
}

/// Move a response body into the queue as the program reads it, never more than
/// `QUEUED_BYTES` ahead, charging the grant's download total for each piece received.
async fn pump(mut response: body::Response, queue: Arc<BodyQueue>, state: Arc<HttpGrantState>) {
    let end = loop {
        loop {
            let room = queue.room.notified();
            {
                let current = queue.lock();
                if current.closed {
                    return;
                }
                if current.queued < QUEUED_BYTES {
                    break;
                }
            }
            room.await;
        }
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(issue) = charge_download(&state, chunk.len()) {
                    break Err(issue);
                }
                let mut current = queue.lock();
                if current.closed {
                    return;
                }
                current.queued += chunk.len();
                current.chunks.push_back(chunk.to_vec());
                drop(current);
                queue.changed.notify_all();
            }
            Ok(None) => break Ok(()),
            Err(error) => break Err(body_error(error)),
        }
    };
    queue.lock().end = Some(end);
    queue.changed.notify_all();
}

/// The reader of a streamed response. It holds the request's slot until it is closed.
struct ResponseReader {
    queue: Arc<BodyQueue>,
    _admission: Admitted,
}

impl ResourceDriver for ResponseReader {
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        self.queue.close();
        Ok(Settlement {
            commitment: extensions::Commitment::Committed,
            detail: "closed".into(),
        })
    }
    fn cancel(&mut self) {
        self.queue.changed.notify_all();
    }
    fn release(&mut self) {
        self.queue.close();
    }
    fn revoke(&mut self) {
        self.queue.close();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
}

impl ByteDriver for ResponseReader {
    fn read_bound(&self) -> usize {
        STREAM_CHUNK
    }
    fn read(&mut self, maximum: usize, waiting: &Waiting<'_>) -> Result<Option<Vec<u8>>, ReadStop> {
        let stopped = |reason| ReadStop {
            reason,
            content: Vec::new(),
        };
        let mut queue = self.queue.lock();
        loop {
            if let Some(front) = queue.chunks.front_mut() {
                let count = front.len().min(maximum).min(STREAM_CHUNK);
                let content = if count == front.len() {
                    queue.chunks.pop_front().unwrap_or_default()
                } else {
                    front.drain(..count).collect()
                };
                queue.queued -= content.len();
                drop(queue);
                self.queue.room.notify_one();
                return Ok(Some(content));
            }
            match queue.end {
                Some(Ok(())) => return Ok(None),
                Some(Err(issue)) => return Err(stopped(http_stop(issue))),
                None => {}
            }
            if queue.closed {
                return Err(stopped(IoStop::Closed));
            }
            if waiting.wait == EffectiveWait::Immediate {
                return Err(stopped(IoStop::WouldBlock));
            }
            if let Some(reason) = waiting.stopped() {
                return Err(stopped(reason));
            }
            queue = self
                .queue
                .changed
                .wait_timeout(queue, waiting.slice())
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    fn write(&mut self, _: &[u8], _: &Waiting<'_>) -> Result<(), WriteStop> {
        Err(WriteStop {
            reason: IoStop::Closed,
            accepted: 0,
            uncertain: 0,
        })
    }
    fn flush(&mut self, _: &Waiting<'_>) -> Result<DomainValue, FlushStop> {
        Err(FlushStop {
            reason: IoStop::Closed,
            completed: None,
        })
    }
}

/// An upload's body as the transport reads it: the pieces the program writes, then its end.
/// A stated length becomes the request's `Content-Length`; without one the body is chunked.
struct UploadBody {
    queue: Arc<BodyQueue>,
    length: Option<u64>,
}

impl http_body::Body for UploadBody {
    type Data = bytes::Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        use std::task::Poll;
        let mut queue = self.queue.lock();
        if queue.closed {
            return Poll::Ready(Some(Err(std::io::Error::other("upload abandoned"))));
        }
        if let Some(chunk) = queue.chunks.pop_front() {
            queue.queued -= chunk.len();
            drop(queue);
            self.queue.changed.notify_all();
            return Poll::Ready(Some(Ok(http_body::Frame::data(bytes::Bytes::from(chunk)))));
        }
        if queue.finished {
            return Poll::Ready(None);
        }
        queue.waker = Some(context.waker().clone());
        Poll::Pending
    }
    fn size_hint(&self) -> http_body::SizeHint {
        self.length.map_or_else(
            http_body::SizeHint::default,
            http_body::SizeHint::with_exact,
        )
    }
}

type PendingResponse = tokio::sync::oneshot::Receiver<Result<body::Response, HttpIssue>>;

/// The writer of an upload. `finish upload` takes its response; closing it abandons the
/// request.
pub struct UploadWriter {
    queue: Arc<BodyQueue>,
    state: Arc<HttpGrantState>,
    length: Option<u64>,
    written: u64,
    response: Option<PendingResponse>,
    admission: Option<Admitted>,
    dispatched: Arc<AtomicBool>,
    /// What the response reader is reserved under when the upload finishes.
    table_grant: GrantRef,
    active: Vec<Arc<AtomicBool>>,
}

impl ResourceDriver for UploadWriter {
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        self.queue.close();
        Ok(Settlement {
            commitment: extensions::Commitment::Unknown,
            detail: "abandoned".into(),
        })
    }
    fn cancel(&mut self) {
        self.queue.changed.notify_all();
    }
    /// A finished upload keeps its request running so its response can be read.
    fn release(&mut self) {
        if !self.queue.lock().finished {
            self.queue.close();
        }
    }
    fn revoke(&mut self) {
        self.queue.close();
    }
    fn bytes(&mut self) -> Option<&mut dyn ByteDriver> {
        Some(self)
    }
    fn http_upload(&mut self) -> Option<&mut UploadWriter> {
        Some(self)
    }
}

impl ByteDriver for UploadWriter {
    fn read_bound(&self) -> usize {
        0
    }
    fn read(&mut self, _: usize, _: &Waiting<'_>) -> Result<Option<Vec<u8>>, ReadStop> {
        Err(ReadStop {
            reason: IoStop::Closed,
            content: Vec::new(),
        })
    }
    fn write(&mut self, content: &[u8], waiting: &Waiting<'_>) -> Result<(), WriteStop> {
        let stopped = |reason| WriteStop {
            reason,
            accepted: 0,
            uncertain: 0,
        };
        let size = content.len() as u64;
        if self
            .length
            .is_some_and(|length| self.written.saturating_add(size) > length)
        {
            return Err(stopped(http_stop(HttpIssue::UploadTooLarge)));
        }
        // Dropping the reservation on any refusal below gives its bytes back.
        let mut reservation = reserve_upload(&self.state, size)
            .map_err(|failure| stopped(http_stop(failure.issue)))?;
        let mut queue = self.queue.lock();
        loop {
            if let Some(Err(issue)) = queue.end {
                return Err(stopped(http_stop(issue)));
            }
            if queue.closed || queue.finished {
                return Err(stopped(IoStop::Closed));
            }
            if queue.queued < QUEUED_BYTES {
                break;
            }
            if waiting.wait == EffectiveWait::Immediate {
                return Err(stopped(IoStop::WouldBlock));
            }
            if let Some(reason) = waiting.stopped() {
                return Err(stopped(reason));
            }
            queue = self
                .queue
                .changed
                .wait_timeout(queue, waiting.slice())
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        for piece in content.chunks(STREAM_CHUNK) {
            queue.queued += piece.len();
            queue.chunks.push_back(piece.to_vec());
        }
        reservation.commit(size);
        let waker = queue.waker.take();
        drop(queue);
        if let Some(waker) = waker {
            waker.wake();
        }
        self.written += size;
        Ok(())
    }
    /// Wait until every written byte was handed to the connection; the receipt counts them.
    fn flush(&mut self, waiting: &Waiting<'_>) -> Result<DomainValue, FlushStop> {
        let stopped = |reason| FlushStop {
            reason,
            completed: None,
        };
        let mut queue = self.queue.lock();
        loop {
            if let Some(Err(issue)) = queue.end {
                return Err(stopped(http_stop(issue)));
            }
            if queue.closed {
                return Err(stopped(IoStop::Closed));
            }
            if queue.chunks.is_empty() {
                return Ok(DomainValue::HttpUpload(self.written));
            }
            if waiting.wait == EffectiveWait::Immediate {
                return Err(stopped(IoStop::WouldBlock));
            }
            if let Some(reason) = waiting.stopped() {
                return Err(stopped(reason));
            }
            queue = self
                .queue
                .changed
                .wait_timeout(queue, waiting.slice())
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

fn table_failure(failure: files::Failure) -> HttpFailure {
    HttpFailure::before(match failure {
        files::Failure::Domain(files::Issue::Denied) => HttpIssue::Denied,
        files::Failure::Domain(files::Issue::Interrupted(_)) => HttpIssue::Cancelled,
        _ => HttpIssue::Busy,
    })
}

impl Host {
    /// The grant as the resource table knows it, issued once and bound to the grant's
    /// revocation.
    fn http_table_grant(&self, grant: Grant) -> Result<GrantRef, HttpFailure> {
        let denied = || HttpFailure::before(HttpIssue::Denied);
        let entry = self.entry(grant, Kind::HttpClient).map_err(|_| denied())?;
        let mut cached = entry.file_resource_grant.lock().map_err(|_| denied())?;
        if let Some(value) = *cached {
            return Ok(value);
        }
        let flags = self
            .file_active(grant, Kind::HttpClient)
            .map_err(|_| denied())?;
        let mut table = self.table().map_err(|_| denied())?;
        let value = table
            .issue_grant(Kind::HttpClient.source())
            .map_err(|_| denied())?;
        table.bind_active(value, flags).map_err(|_| denied())?;
        *cached = Some(value);
        Ok(value)
    }

    /// Room in the resource table and in the task's directions for one stream, taken before
    /// any network work.
    fn http_reserve(
        &self,
        table_grant: GrantRef,
        kind: &str,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<(ResourceReservation, DirectionPermit), HttpFailure> {
        let directions = self
            .io_work()
            .ok_or_else(|| HttpFailure::before(HttpIssue::Unavailable))?
            .io_directions_per_task;
        let mut table = self
            .table()
            .map_err(|_| HttpFailure::before(HttpIssue::Unavailable))?;
        let reservation = table
            .reserve_resource(table_grant, kind, task, b)
            .map_err(table_failure)?;
        let permit = table
            .reserve_direction(task, directions, b)
            .map_err(table_failure)?;
        Ok((reservation, permit))
    }

    fn http_publish(
        &self,
        reservation: ResourceReservation,
        permit: DirectionPermit,
        task: TaskId,
        b: &files::Budget<'_>,
        driver: Box<dyn ResourceDriver>,
    ) -> Result<ResourceRef, HttpFailure> {
        let mut driver = Some(driver);
        let result = {
            let mut table = self
                .table()
                .map_err(|_| HttpFailure::before(HttpIssue::Unavailable))?;
            let result = table.publish_reserved(reservation, task, b.bytes as u64, &mut driver);
            drop(permit);
            result
        };
        if let Some(mut driver) = driver {
            driver.release();
        }
        result.map_err(|_| HttpFailure {
            issue: HttpIssue::Denied,
            commitment: Commitment::Unknown,
        })
    }

    /// The reader of a response whose head has arrived. Without `receive-body` the body is not
    /// read, and the reader ends at once.
    #[allow(clippy::too_many_arguments)]
    fn http_reader(
        &self,
        response: body::Response,
        state: Arc<HttpGrantState>,
        admission: Admitted,
        executor: &Executor,
        reservation: ResourceReservation,
        permit: DirectionPermit,
        task: TaskId,
        b: &files::Budget<'_>,
    ) -> Result<StreamedHead, HttpFailure> {
        let unknown = |issue| HttpFailure {
            issue,
            commitment: Commitment::Unknown,
        };
        let headers = received_headers(&response).map_err(unknown)?;
        let status = response.status().as_u16();
        let queue = Arc::new(BodyQueue::default());
        if state.policy.actions.receive_body {
            executor.spawn(pump(response, queue.clone(), state));
        } else {
            queue.lock().end = Some(Ok(()));
        }
        let reader = ResponseReader {
            queue,
            _admission: admission,
        };
        let body = self.http_publish(reservation, permit, task, b, Box::new(reader))?;
        Ok(StreamedHead {
            status,
            headers,
            body,
        })
    }

    /// `open response`: the status and headers, with a reader for the body.
    pub fn http_open_response(
        &self,
        grant: Grant,
        request: HttpRequest,
        deadline: Instant,
        cancellation: Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<StreamedHead, HttpFailure> {
        let table_grant = self.http_table_grant(grant)?;
        b.active = self
            .file_active(grant, Kind::HttpClient)
            .map_err(|_| HttpFailure::before(HttpIssue::Denied))?;
        let (reservation, permit) = self.http_reserve(table_grant, "Rava.IO.Reader", task, b)?;
        let upload = request.body.len() as u64;
        let Started {
            state,
            planned,
            admission,
            executor,
            resolver,
            protected,
            upload: uploading,
        } = self.http_start(grant, &request, upload, deadline, &cancellation)?;
        let work_state = state.clone();
        let response = executor
            .run_task(async move {
                let dispatched = AtomicBool::new(false);
                let work = async {
                    let state = &work_state;
                    let client = connect(
                        state,
                        &protected,
                        resolver.as_ref(),
                        &planned,
                        deadline,
                        false,
                    )
                    .await?;
                    let builder =
                        prepare(&client, state, &planned, request.method, &request.headers)?
                            .body(request.body);
                    submit(builder, &dispatched).await
                };
                guarded(work, deadline, &cancellation, &dispatched).await
            })
            .unwrap_or(Err(HttpFailure {
                issue: HttpIssue::Unavailable,
                commitment: Commitment::Unknown,
            }));
        settle_upload(uploading, upload, &response);
        let response = response?;
        self.http_reader(
            response,
            state,
            admission,
            executor,
            reservation,
            permit,
            task,
            b,
        )
    }

    /// `open upload`: send the head of a request whose body the program then writes through
    /// the returned writer.
    #[allow(clippy::too_many_arguments)]
    pub fn http_open_upload(
        &self,
        grant: Grant,
        request: HttpRequest,
        length: Option<u64>,
        deadline: Instant,
        cancellation: Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<ResourceRef, HttpFailure> {
        use HttpIssue::*;
        if !request.body.is_empty() {
            return Err(HttpFailure::before(Denied));
        }
        if let Some(state) = self.http.grants.get(&grant.index)
            && !state.policy.actions.send_body
        {
            return Err(HttpFailure::before(ActionNotGranted));
        }
        let table_grant = self.http_table_grant(grant)?;
        let active = self
            .file_active(grant, Kind::HttpClient)
            .map_err(|_| HttpFailure::before(Denied))?;
        b.active = active.clone();
        let (reservation, permit) = self.http_reserve(table_grant, "Rava.IO.Writer", task, b)?;
        let Started {
            state,
            planned,
            admission,
            executor,
            resolver,
            protected,
            upload: _,
        } = self.http_start(grant, &request, 0, deadline, &cancellation)?;
        let queue = Arc::new(BodyQueue::default());
        let dispatched = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let work_state = state.clone();
        let work_queue = queue.clone();
        let work_dispatched = dispatched.clone();
        let connected = executor
            .run_task(async move {
                let unsent = AtomicBool::new(false);
                let work = async {
                    let state = &work_state;
                    let client = connect(
                        state,
                        &protected,
                        resolver.as_ref(),
                        &planned,
                        deadline,
                        false,
                    )
                    .await?;
                    prepare(&client, state, &planned, request.method, &request.headers)
                };
                guarded(work, deadline, &cancellation, &unsent).await
            })
            .unwrap_or(Err(HttpFailure::before(Unavailable)))?;
        let builder = connected.body(reqwest::Body::wrap(UploadBody {
            queue: queue.clone(),
            length,
        }));
        executor.spawn(async move {
            let result = submit(builder, &work_dispatched).await;
            if let Err(issue) = &result {
                work_queue.lock().end = Some(Err(*issue));
                work_queue.changed.notify_all();
            }
            let _ = sender.send(result);
        });
        let writer = UploadWriter {
            queue,
            state,
            length,
            written: 0,
            response: Some(receiver),
            admission: Some(admission),
            dispatched,
            table_grant,
            active,
        };
        self.http_publish(reservation, permit, task, b, Box::new(writer))
    }

    /// `finish upload`: end the body and wait for the response head, returning it with a
    /// reader for the response body. A body shorter than its stated length is
    /// `IncompleteUpload`, and the request is abandoned.
    pub fn http_finish_upload(
        &self,
        upload: ResourceRef,
        deadline: Instant,
        cancellation: Cancellation,
        task: TaskId,
        b: &mut files::Budget<'_>,
    ) -> Result<StreamedHead, HttpFailure> {
        use HttpIssue::*;
        let unknown = |issue| HttpFailure {
            issue,
            commitment: Commitment::Unknown,
        };
        if upload.kind() != "Rava.IO.Writer" {
            return Err(HttpFailure::before(Denied));
        }
        let mut used = self
            .table()
            .map_err(|_| HttpFailure::before(Unavailable))?
            .begin_settlement(upload, task)
            .map_err(|_| HttpFailure::before(Denied))?;
        let taken = used.driver.http_upload().map(|writer| {
            let complete = writer.length.is_none_or(|length| length == writer.written);
            let mut queue = writer.queue.lock();
            queue.finished = complete;
            let waker = queue.waker.take();
            drop(queue);
            if let Some(waker) = waker {
                waker.wake();
            }
            (
                complete,
                writer.response.take(),
                writer.admission.take(),
                writer.dispatched.clone(),
                writer.state.clone(),
                writer.table_grant,
                writer.active.clone(),
            )
        });
        self.table()
            .map_err(|_| HttpFailure::before(Unavailable))?
            .end_settlement(used);
        let Some((
            complete,
            Some(response),
            Some(admission),
            dispatched,
            state,
            table_grant,
            active,
        )) = taken
        else {
            return Err(HttpFailure::before(Denied));
        };
        if !complete {
            return Err(unknown(IncompleteUpload));
        }
        b.active = active;
        let (reservation, permit) = self.http_reserve(table_grant, "Rava.IO.Reader", task, b)?;
        let executor = self
            .http
            .executor
            .get()
            .and_then(|executor| executor.as_ref().ok())
            .ok_or_else(|| unknown(Unavailable))?;
        let response = executor
            .run_task(async move {
                let work = async { response.await.unwrap_or(Err(Unavailable)) };
                guarded(work, deadline, &cancellation, &dispatched).await
            })
            .unwrap_or(Err(unknown(Unavailable)))?;
        self.http_reader(
            response,
            state,
            admission,
            executor,
            reservation,
            permit,
            task,
            b,
        )
    }
}

/// What a narrowing keeps of an HTTP grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpNarrowing {
    /// Exactly these origins, given as URLs, each allowed by the grant.
    Origins(Vec<String>),
    /// These path prefixes, each within the grant's.
    Paths(Vec<String>),
    /// Exactly these methods and actions, each already held.
    Restrict {
        methods: Vec<Method>,
        actions: HttpActions,
    },
    /// A total of uploaded bytes no larger than any the grant has.
    Uploads(u64),
    /// A total of downloaded bytes no larger than any the grant has.
    Downloads(u64),
}

/// The origin a URL names, refusing a URL with user information.
fn url_origin(text: &str) -> Option<Origin> {
    let url = url::Url::parse(text).ok()?;
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = match url.host()? {
        url::Host::Domain(name) => name.to_ascii_lowercase(),
        url::Host::Ipv4(address) => address.to_string(),
        url::Host::Ipv6(address) => format!("[{address}]"),
    };
    Some(Origin {
        scheme: Scheme::parse(url.scheme())?,
        host,
        port: url.port_or_known_default()?,
    })
}

/// Whether `policy` reaches `origin` by its origins, schemes and ports. Addresses are checked
/// when a request resolves.
fn reaches(policy: &HttpPolicy, origin: &Origin) -> bool {
    policy.schemes.contains(&origin.scheme)
        && match &policy.origins {
            Origins::Any => true,
            Origins::Listed(listed) => listed.contains(origin),
        }
        && policy
            .ports
            .as_ref()
            .is_none_or(|ports| ports.contains(&origin.port))
}

/// The narrower policy, or `None` when it asks for more than `held` holds.
fn narrowed_policy(held: &HttpPolicy, narrowing: &HttpNarrowing) -> Option<HttpPolicy> {
    let mut policy = held.clone();
    match narrowing {
        HttpNarrowing::Origins(urls) => {
            let mut origins = Vec::new();
            for url in urls {
                let origin = url_origin(url)?;
                if !reaches(held, &origin) {
                    return None;
                }
                if !origins.contains(&origin) {
                    origins.push(origin);
                }
            }
            policy
                .credentials
                .retain(|credential| origins.contains(&credential.origin));
            policy.origins = Origins::Listed(origins);
        }
        HttpNarrowing::Paths(prefixes) => {
            for prefix in prefixes {
                if !prefix.starts_with('/') {
                    return None;
                }
                if let Some(paths) = &held.paths
                    && !paths.iter().any(|path| path_within(prefix, path))
                {
                    return None;
                }
            }
            policy.paths = Some(prefixes.clone());
        }
        HttpNarrowing::Restrict { methods, actions } => {
            let have = held.actions;
            if methods.iter().any(|method| !held.methods.contains(method))
                || (actions.request && !have.request)
                || (actions.send_body && !have.send_body)
                || (actions.receive_body && !have.receive_body)
            {
                return None;
            }
            let mut kept = Vec::new();
            for method in methods {
                if !kept.contains(method) {
                    kept.push(*method);
                }
            }
            policy.methods = kept;
            policy.actions = *actions;
        }
        // Totals live in the grant's ledgers, so the policy itself is unchanged.
        HttpNarrowing::Uploads(_) | HttpNarrowing::Downloads(_) => {}
    }
    Some(policy)
}

impl Host {
    /// A new HTTP grant holding less than `grant`. It shares the grant's revocation, lifetime
    /// and totals, and asking for more than the grant holds is `Denied`.
    pub fn narrow_http(
        &mut self,
        grant: Grant,
        narrowing: HttpNarrowing,
    ) -> Result<Grant, NarrowingIssue> {
        self.entry(grant, Kind::HttpClient)
            .map_err(|_| NarrowingIssue::Denied)?;
        let parent = self
            .http
            .grants
            .get(&grant.index)
            .cloned()
            .ok_or(NarrowingIssue::Denied)?;
        let policy = narrowed_policy(&parent.policy, &narrowing).ok_or(NarrowingIssue::Denied)?;
        let (uploads, downloads) = match narrowing {
            HttpNarrowing::Uploads(limit) => (
                parent
                    .uploads
                    .with_total(limit, None)
                    .ok_or(NarrowingIssue::Denied)?,
                parent.downloads.clone(),
            ),
            HttpNarrowing::Downloads(limit) => (
                parent.uploads.clone(),
                parent
                    .downloads
                    .with_total(limit, None)
                    .ok_or(NarrowingIssue::Denied)?,
            ),
            _ => (parent.uploads.clone(), parent.downloads.clone()),
        };
        // Each credential the narrower grant keeps keeps its value.
        let credentials = policy
            .credentials
            .iter()
            .filter_map(|kept| {
                parent
                    .policy
                    .credentials
                    .iter()
                    .position(|held| held == kept)
                    .and_then(|index| parent.credentials.get(index).cloned())
            })
            .collect();
        let narrowed = self.narrowed(grant, Kind::HttpClient, |_| {})?;
        self.http.grants.insert(
            narrowed.index,
            Arc::new(HttpGrantState {
                policy,
                pool: Mutex::default(),
                connections: parent.connections.clone(),
                proxy_credential: parent.proxy_credential.clone(),
                live: self
                    .entry(narrowed, Kind::HttpClient)
                    .map_err(|_| NarrowingIssue::Denied)?
                    .lineage
                    .clone(),
                revoked: Cancellation::default(),
                watching: AtomicBool::new(false),
                credentials,
                roots: parent.roots.clone(),
                uploads,
                downloads,
                active: AtomicUsize::new(0),
                pending: AtomicUsize::new(0),
            }),
        );
        Ok(narrowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http_policy::{AddressClass, Credential, HttpActions};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// A local server that answers each connection with `reply` and sends back the request head
    /// it received.
    fn server(reply: &'static str, connections: usize) -> (u16, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(connections) {
                let mut stream = stream.unwrap();
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                let _ = sender.send(String::from_utf8_lossy(&head).into_owned());
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (port, receiver)
    }

    fn local(port: u16) -> HttpPolicy {
        let mut policy =
            HttpPolicy::site(Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap());
        policy.address_classes = vec![AddressClass::Loopback];
        policy
    }

    fn get(url: String) -> HttpRequest {
        HttpRequest {
            method: Method::Get,
            url,
            headers: vec![],
            body: vec![],
        }
    }

    fn send(host: &Host, grant: Grant, request: HttpRequest) -> Result<HttpResponse, HttpFailure> {
        host.http_send(
            grant,
            request,
            Instant::now() + Duration::from_secs(20),
            Cancellation::default(),
        )
    }

    const HELLO: &str = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello";

    /// A local HTTPS server on `address` with the transport fixtures' certificate, which names
    /// `provider.test`, `localhost` and `127.0.0.1` and is signed by the fixture CA. It answers
    /// each completed handshake with `HELLO`.
    fn tls_server(address: &str, connections: usize) -> u16 {
        let certificate = rustls::pki_types::CertificateDer::from(
            include_bytes!("../tests/tls/server.der").to_vec(),
        );
        let key =
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
                include_bytes!("../tests/tls/server-key.der").to_vec(),
            ));
        let config = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![certificate], key)
                .unwrap(),
        );
        let listener = TcpListener::bind(format!("{address}:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(connections) {
                let Ok(stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let connection = rustls::ServerConnection::new(config.clone()).unwrap();
                let mut stream = rustls::StreamOwned::new(connection, stream);
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => head.push(byte[0]),
                        _ => break,
                    }
                }
                if head.ends_with(b"\r\n\r\n") {
                    let _ = stream.write_all(HELLO.as_bytes());
                    let _ = stream.flush();
                }
            }
        });
        port
    }

    #[test]
    fn a_private_ca_is_trusted_only_where_granted_and_the_name_is_checked() {
        let directory = std::env::temp_dir().join(format!("rava-http-tls-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let ca = directory.join("ca.pem");
        std::fs::write(&ca, include_bytes!("../tests/tls/ca.pem")).unwrap();
        let https = |authority: String, trust: TlsTrust| {
            let mut policy =
                HttpPolicy::site(Origin::parse(&format!("https://{authority}")).unwrap());
            policy.address_classes = vec![AddressClass::Loopback];
            policy.tls_trust = trust;
            policy
        };
        let before = |issue| HttpFailure {
            issue,
            commitment: Commitment::NotSubmitted,
        };
        let mut host = Host::memory();
        // The granted CA verifies the certificate for 127.0.0.1.
        let port = tls_server("127.0.0.1", 1);
        let trusted = host
            .http_grant(
                "trusted",
                https(
                    format!("127.0.0.1:{port}"),
                    TlsTrust::Certificates(ca.clone()),
                ),
            )
            .unwrap();
        let response = send(&host, trusted, get(format!("https://127.0.0.1:{port}/"))).unwrap();
        assert_eq!(
            (response.status, response.body.as_slice()),
            (200, &b"hello"[..])
        );
        // Nothing falls back to http: the same origin over http is not granted.
        assert_eq!(
            send(&host, trusted, get(format!("http://127.0.0.1:{port}/"))).unwrap_err(),
            before(HttpIssue::SchemeNotGranted)
        );
        // The public roots do not know the fixture CA.
        let port = tls_server("127.0.0.1", 1);
        let public = host
            .http_grant(
                "public",
                https(format!("127.0.0.1:{port}"), TlsTrust::Public),
            )
            .unwrap();
        assert_eq!(
            send(&host, public, get(format!("https://127.0.0.1:{port}/"))).unwrap_err(),
            before(HttpIssue::TlsFailure)
        );
        // The certificate does not name ::1, though the granted CA signed it.
        let port = tls_server("[::1]", 1);
        let unnamed = host
            .http_grant(
                "unnamed",
                https(format!("[::1]:{port}"), TlsTrust::Certificates(ca)),
            )
            .unwrap();
        assert_eq!(
            send(&host, unnamed, get(format!("https://[::1]:{port}/"))).unwrap_err(),
            before(HttpIssue::TlsFailure)
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_granted_request_round_trips_and_the_host_owns_the_framing() {
        let (port, heads) = server(HELLO, 1);
        let mut host = Host::memory();
        let grant = host.http_grant("web", local(port)).unwrap();
        let response = send(&host, grant, get(format!("http://127.0.0.1:{port}/items"))).unwrap();
        assert_eq!(
            (response.status, response.body.as_slice()),
            (200, &b"hello"[..])
        );
        let head = heads.recv().unwrap().to_ascii_lowercase();
        assert!(head.starts_with("get /items http/1.1\r\n"), "{head}");
        assert!(head.contains(&format!("host: 127.0.0.1:{port}")), "{head}");
        assert!(head.contains("accept-encoding: gzip, deflate"), "{head}");
    }

    #[test]
    fn an_error_status_is_a_response() {
        let (port, _heads) = server(
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            1,
        );
        let mut host = Host::memory();
        let grant = host.http_grant("web", local(port)).unwrap();
        let response = send(
            &host,
            grant,
            get(format!("http://127.0.0.1:{port}/missing")),
        )
        .unwrap();
        assert_eq!(response.status, 404);
    }

    #[test]
    fn checks_before_the_network_send_nothing() {
        let (port, heads) = server(HELLO, 1);
        let mut host = Host::memory();
        let grant = host.http_grant("web", local(port)).unwrap();
        let refused = |request: HttpRequest| send(&host, grant, request).unwrap_err();
        let before = |issue| HttpFailure {
            issue,
            commitment: Commitment::NotSubmitted,
        };
        assert_eq!(
            refused(get(format!("http://127.0.0.2:{port}/"))),
            before(HttpIssue::OriginNotGranted)
        );
        assert_eq!(
            refused(get(format!("https://127.0.0.1:{port}/"))),
            before(HttpIssue::SchemeNotGranted)
        );
        assert_eq!(
            refused(get(format!("http://user:secret@127.0.0.1:{port}/"))),
            before(HttpIssue::CredentialInUrl)
        );
        let mut framed = get(format!("http://127.0.0.1:{port}/"));
        framed
            .headers
            .push(("Transfer-Encoding".into(), b"chunked".to_vec()));
        assert_eq!(refused(framed), before(HttpIssue::ReservedHeader));
        let mut no_body = local(port);
        no_body.actions.send_body = false;
        let narrow = host.http_grant("narrow", no_body).unwrap();
        let mut posted = get(format!("http://127.0.0.1:{port}/"));
        posted.method = Method::Post;
        posted.body = b"x".to_vec();
        assert_eq!(
            send(&host, narrow, posted).unwrap_err(),
            before(HttpIssue::ActionNotGranted)
        );
        assert!(heads.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_protected_name_and_an_ungranted_address_class_are_refused() {
        let mut host = Host::memory();
        let mut policy =
            HttpPolicy::site(Origin::parse("http://metadata.google.internal").unwrap());
        policy.address_classes = vec![AddressClass::Public];
        let grant = host.http_grant("metadata", policy).unwrap();
        assert_eq!(
            send(&host, grant, get("http://metadata.google.internal/".into()))
                .unwrap_err()
                .issue,
            HttpIssue::ProtectedDestination
        );
        let (port, heads) = server(HELLO, 1);
        let mut public_only = local(port);
        public_only.address_classes = vec![AddressClass::Public];
        let grant = host.http_grant("public", public_only).unwrap();
        assert_eq!(
            send(&host, grant, get(format!("http://127.0.0.1:{port}/"))).unwrap_err(),
            HttpFailure::before(HttpIssue::AddressRefused)
        );
        assert!(heads.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn environment_grants_secret_slots_and_http_credentials_never_share_a_variable() {
        let mut policy = local(1);
        policy.credentials = vec![Credential {
            origin: Origin::parse("http://127.0.0.1:1").unwrap(),
            methods: None,
            paths: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
            credential_env: "TEST_TOKEN".into(),
        }];
        let settings = || crate::EnvironmentRequest {
            name: "settings".into(),
            names: vec!["APP_MODE".into(), "TEST_TOKEN".into()],
            maximum_bytes: 64,
        };
        let values = [
            ("APP_MODE".to_owned(), Some(b"live".to_vec())),
            ("TEST_TOKEN".to_owned(), Some(b"t0k".to_vec())),
        ];
        let token = |name: &str| (name == "TEST_TOKEN").then(|| "t0k".to_owned());
        let io_host = || {
            let mut host = Host::memory();
            host.install_io_work(
                crate::IOWorkPolicy::release(crate::RELEASE_CLEANUP_GRACE).unwrap(),
            )
            .unwrap();
            host
        };
        // The credential first, then the environment grant.
        let mut host = io_host();
        host.http_grant_with("api", policy.clone(), token).unwrap();
        let error = host
            .environment_grant_with(settings(), &values)
            .unwrap_err();
        assert!(
            format!("{error:?}").contains("HTTP client credential"),
            "{error:?}"
        );
        // The environment grant first, then the credential.
        let mut host = io_host();
        host.environment_grant_with(settings(), &values).unwrap();
        assert!(host.http_grant_with("api", policy.clone(), token).is_err());
        // A secret slot on the credential's variable is refused in either order, since a
        // secret-export grant would hand its value to the program.
        let secrets = || crate::security::SecretRequest {
            name: "keys".into(),
            slots: vec![crate::security::SecretSlot {
                name: "token".into(),
                purpose: crate::security::Purpose::Secret,
                credential_env: "TEST_TOKEN".into(),
                encoding: crate::security::Encoding::Utf8,
                uses: vec![],
            }],
            create: vec![],
            maximum_live_handles: 8,
            maximum_live_bytes: 4096,
            maximum_operations: 100,
            maximum_password_operations: 4,
            maximum_in_flight: 4,
        };
        let mut host = io_host();
        host.http_grant_with("api", policy.clone(), token).unwrap();
        let error = host.secret_grant_with(secrets(), &values).unwrap_err();
        assert!(
            format!("{error:?}").contains("HTTP client credential"),
            "{error:?}"
        );
        let mut host = io_host();
        host.secret_grant_with(secrets(), &values).unwrap();
        let error = host.http_grant_with("api", policy, token).unwrap_err();
        assert!(format!("{error:?}").contains("secret slot"), "{error:?}");
        // And a secret slot and an environment grant never share a variable either.
        let mut host = io_host();
        host.secret_grant_with(secrets(), &values).unwrap();
        assert!(host.environment_grant_with(settings(), &values).is_err());
        let mut host = io_host();
        host.environment_grant_with(settings(), &values).unwrap();
        assert!(host.secret_grant_with(secrets(), &values).is_err());
    }

    #[test]
    fn a_credential_reaches_only_its_methods_and_paths() {
        let (port, heads) = server(HELLO, 2);
        let mut policy = local(port);
        policy.credentials = vec![Credential {
            origin: Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
            methods: Some(vec![Method::Get]),
            paths: Some(vec!["/v1/".into()]),
            header: "authorization".into(),
            prefix: "Bearer ".into(),
            credential_env: "TEST_TOKEN".into(),
        }];
        let mut host = Host::memory();
        let grant = host
            .http_grant_with("api", policy, |name| {
                (name == "TEST_TOKEN").then(|| "t0k".into())
            })
            .unwrap();
        send(
            &host,
            grant,
            get(format!("http://127.0.0.1:{port}/v1/items")),
        )
        .unwrap();
        assert!(
            heads
                .recv()
                .unwrap()
                .to_ascii_lowercase()
                .contains("authorization: bearer t0k")
        );
        send(
            &host,
            grant,
            get(format!("http://127.0.0.1:{port}/v10/items")),
        )
        .unwrap();
        assert!(
            !heads
                .recv()
                .unwrap()
                .to_ascii_lowercase()
                .contains("authorization")
        );
        let mut own = get(format!("http://127.0.0.1:{port}/v1/items"));
        own.headers.push(("Authorization".into(), b"mine".to_vec()));
        assert_eq!(
            send(&host, grant, own).unwrap_err(),
            HttpFailure::before(HttpIssue::ReservedHeader)
        );
    }

    #[test]
    fn a_response_past_the_buffered_bound_and_a_body_not_granted() {
        let (port, _heads) = server(HELLO, 2);
        let mut host = Host::memory();
        let mut small = local(port);
        small.limits.buffered_response = Some(3);
        let grant = host.http_grant("small", small).unwrap();
        assert_eq!(
            send(&host, grant, get(format!("http://127.0.0.1:{port}/"))).unwrap_err(),
            HttpFailure {
                issue: HttpIssue::ResponseTooLarge,
                commitment: Commitment::Unknown,
            }
        );
        let mut headers_only = local(port);
        headers_only.actions = HttpActions {
            request: true,
            send_body: false,
            receive_body: false,
        };
        let grant = host.http_grant("heads", headers_only).unwrap();
        let response = send(&host, grant, get(format!("http://127.0.0.1:{port}/"))).unwrap();
        assert_eq!((response.status, response.body.len()), (200, 0));
    }

    /// A server that reads one request with its body, by `Content-Length` or chunked, and
    /// answers with the number of body bytes it received.
    fn upload_server() -> (u16, mpsc::Receiver<(String, Vec<u8>)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let mut head = String::new();
            let mut line = String::new();
            while line != "\r\n" {
                line.clear();
                std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
                head.push_str(&line);
            }
            let lower = head.to_ascii_lowercase();
            let mut body = Vec::new();
            if let Some(length) = lower
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .map(|n| n.trim().parse::<usize>().unwrap())
            {
                body.resize(length, 0);
                reader.read_exact(&mut body).unwrap();
            } else {
                loop {
                    line.clear();
                    std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
                    let size = usize::from_str_radix(line.trim(), 16).unwrap();
                    let mut piece = vec![0; size + 2];
                    reader.read_exact(&mut piece).unwrap();
                    if size == 0 {
                        break;
                    }
                    body.extend_from_slice(&piece[..size]);
                }
            }
            let reply = format!(
                "HTTP/1.1 201 Created\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len().to_string().len(),
                body.len()
            );
            reader.get_mut().write_all(reply.as_bytes()).unwrap();
            let _ = sender.send((head, body));
        });
        (port, receiver)
    }

    fn streaming_host() -> Host {
        let mut host = Host::memory();
        host.install_io_work(crate::IOWorkPolicy::release(crate::RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        host
    }

    fn budget(cancellation: &Cancellation) -> files::Budget<'_> {
        files::Budget {
            maximum_entries: 1024,
            maximum_bytes: 1 << 20,
            maximum_steps: 1_000_000,
            entries: 0,
            bytes: 0,
            retained_metadata: 0,
            steps: 0,
            cancellation,
            active: Vec::new(),
        }
    }

    fn read_all(host: &Host, reader: ResourceRef) -> Vec<u8> {
        let cancellation = Cancellation::default();
        let mut body = Vec::new();
        while let Some(piece) = host
            .read_bytes(
                reader,
                1,
                Some(STREAM_CHUNK),
                Ok(EffectiveWait::Unbounded),
                &cancellation,
            )
            .unwrap()
            .unwrap()
        {
            body.extend(piece);
        }
        host.close_resource(reader, 1).unwrap().unwrap();
        body
    }

    #[test]
    fn a_streamed_response_reads_past_the_buffered_bound() {
        let reply: &'static str = Box::leak(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: 300000\r\nConnection: close\r\n\r\n{}",
                "a".repeat(300_000)
            )
            .into_boxed_str(),
        );
        let (port, _heads) = server(reply, 1);
        let mut host = streaming_host();
        let mut policy = local(port);
        policy.limits.buffered_response = Some(1000);
        let grant = host.http_grant("web", policy).unwrap();
        let cancellation = Cancellation::default();
        let head = host
            .http_open_response(
                grant,
                get(format!("http://127.0.0.1:{port}/large")),
                Instant::now() + Duration::from_secs(20),
                cancellation.clone(),
                1,
                &mut budget(&cancellation),
            )
            .unwrap();
        assert_eq!(head.status, 200);
        assert_eq!(read_all(&host, head.body).len(), 300_000);
    }

    fn upload(host: &Host, grant: Grant, port: u16, length: Option<u64>) -> ResourceRef {
        let cancellation = Cancellation::default();
        let mut request = get(format!("http://127.0.0.1:{port}/upload"));
        request.method = Method::Put;
        host.http_open_upload(
            grant,
            request,
            length,
            Instant::now() + Duration::from_secs(20),
            cancellation.clone(),
            1,
            &mut budget(&cancellation),
        )
        .unwrap()
    }

    fn finish(host: &Host, writer: ResourceRef) -> Result<StreamedHead, HttpFailure> {
        let cancellation = Cancellation::default();
        host.http_finish_upload(
            writer,
            Instant::now() + Duration::from_secs(20),
            cancellation.clone(),
            1,
            &mut budget(&cancellation),
        )
    }

    #[test]
    fn an_upload_streams_with_and_without_a_stated_length() {
        for length in [Some(1_000_000), None] {
            let (port, received) = upload_server();
            let mut host = streaming_host();
            let grant = host.http_grant("web", local(port)).unwrap();
            let writer = upload(&host, grant, port, length);
            let cancellation = Cancellation::default();
            for piece in vec![b'x'; 1_000_000].chunks(50_000) {
                host.write_bytes(
                    writer,
                    1,
                    piece,
                    Ok(EffectiveWait::Unbounded),
                    &cancellation,
                )
                .unwrap()
                .unwrap();
            }
            assert_eq!(
                host.flush_writer(writer, 1, Ok(EffectiveWait::Unbounded), &cancellation)
                    .unwrap()
                    .unwrap(),
                DomainValue::HttpUpload(1_000_000)
            );
            let head = finish(&host, writer).unwrap();
            assert_eq!(head.status, 201);
            assert_eq!(read_all(&host, head.body), b"1000000");
            let (request, body) = received.recv().unwrap();
            assert_eq!(body.len(), 1_000_000);
            let lower = request.to_ascii_lowercase();
            match length {
                Some(_) => assert!(lower.contains("content-length: 1000000"), "{request}"),
                None => assert!(lower.contains("transfer-encoding: chunked"), "{request}"),
            }
        }
    }

    #[test]
    fn an_upload_past_its_total_or_short_of_its_length_is_refused() {
        let (port, _received) = upload_server();
        let mut host = streaming_host();
        let mut policy = local(port);
        policy.limits.upload_total = Some(10);
        let grant = host.http_grant("web", policy).unwrap();
        let writer = upload(&host, grant, port, Some(20));
        let cancellation = Cancellation::default();
        let write = |content: &[u8]| {
            host.write_bytes(
                writer,
                1,
                content,
                Ok(EffectiveWait::Unbounded),
                &cancellation,
            )
            .unwrap()
        };
        write(b"0123456789").unwrap();
        assert_eq!(
            write(b"x").unwrap_err().reason,
            IoStop::Domain(DomainValue::Http(HttpIssue::UploadTooLarge))
        );
        assert_eq!(
            finish(&host, writer).unwrap_err(),
            HttpFailure {
                issue: HttpIssue::IncompleteUpload,
                commitment: Commitment::Unknown,
            }
        );
    }

    #[test]
    fn a_narrowed_grant_holds_less_and_shares_revocation_and_totals() {
        let (port, _heads) = server(HELLO, 2);
        let mut host = Host::memory();
        let mut policy = local(port);
        policy.origins = Origins::Listed(vec![
            Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
            Origin::parse(&format!("http://localhost:{port}")).unwrap(),
        ]);
        policy.ports = None;
        policy.limits.upload_total = Some(8);
        let parent = host.http_grant("web", policy).unwrap();
        let here = format!("http://127.0.0.1:{port}");
        let only_here = host
            .narrow_http(
                parent,
                HttpNarrowing::Origins(vec![format!("{here}/any/path")]),
            )
            .unwrap();
        assert_eq!(
            send(&host, only_here, get(format!("http://localhost:{port}/"))).unwrap_err(),
            HttpFailure::before(HttpIssue::OriginNotGranted)
        );
        assert_eq!(
            host.narrow_http(
                parent,
                HttpNarrowing::Origins(vec!["http://example.com".into()])
            ),
            Err(NarrowingIssue::Denied)
        );
        let get_only = host
            .narrow_http(
                only_here,
                HttpNarrowing::Restrict {
                    methods: vec![Method::Get],
                    actions: HttpActions {
                        request: true,
                        send_body: false,
                        receive_body: true,
                    },
                },
            )
            .unwrap();
        let mut posted = get(format!("{here}/"));
        posted.method = Method::Post;
        assert_eq!(
            send(&host, get_only, posted).unwrap_err(),
            HttpFailure::before(HttpIssue::MethodNotGranted)
        );
        let small = host.narrow_http(parent, HttpNarrowing::Uploads(5)).unwrap();
        assert_eq!(
            host.narrow_http(small, HttpNarrowing::Uploads(6)),
            Err(NarrowingIssue::Denied)
        );
        let mut six = get(format!("{here}/"));
        six.method = Method::Post;
        six.body = b"123456".to_vec();
        assert_eq!(
            send(&host, small, six.clone()).unwrap_err(),
            HttpFailure::before(HttpIssue::UploadTooLarge)
        );
        send(&host, parent, six).unwrap();
        let mut three = get(format!("{here}/"));
        three.method = Method::Post;
        three.body = b"123".to_vec();
        assert_eq!(
            send(&host, small, three).unwrap_err(),
            HttpFailure::before(HttpIssue::UploadTooLarge),
            "the parent's total of 8 has 2 left"
        );
        host.revoke(parent).unwrap();
        assert_eq!(
            send(&host, get_only, get(format!("{here}/"))).unwrap_err(),
            HttpFailure::before(HttpIssue::Denied)
        );
    }

    #[test]
    fn a_redirect_target_resolves_against_the_request() {
        let headers = vec![("Location".to_owned(), b"/next?x=1".to_vec())];
        assert_eq!(
            redirect_target(302, &headers, "https://example.com/start").as_deref(),
            Some("https://example.com/next?x=1")
        );
        assert_eq!(redirect_target(200, &headers, "https://example.com/"), None);
    }
}
