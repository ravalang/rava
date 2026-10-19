//! Authorized, single-attempt HTTPS transport for compiled service adapters.
use crate::{
    Host,
    providers::{ProviderHandle, ProviderState},
};
use rava_services::{
    contracts::CommitState,
    provider::ServiceKind,
    routes::{ProtocolStep, Target},
};
use reqwest::{
    Client,
    header::{CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    future::Future,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Cancellation {
    signal: Arc<tokio::sync::watch::Sender<bool>>,
    parents: Arc<[Cancellation]>,
}
impl Default for Cancellation {
    fn default() -> Self {
        Self {
            signal: Arc::new(tokio::sync::watch::channel(false).0),
            parents: Arc::from([]),
        }
    }
}
impl fmt::Debug for Cancellation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Cancellation")
            .field(&self.is_cancelled())
            .finish()
    }
}
impl Cancellation {
    pub fn cancel(&self) {
        self.signal.send_replace(true);
    }
    pub fn is_cancelled(&self) -> bool {
        *self.signal.borrow() || self.parents.iter().any(Self::is_cancelled)
    }
    pub fn linked(parents: Vec<Self>) -> Self {
        Self {
            parents: parents.into(),
            ..Self::default()
        }
    }
    pub(crate) fn cancelled(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let mut receiver = self.signal.subscribe();
            let own = Box::pin(async move {
                loop {
                    if *receiver.borrow_and_update() {
                        return;
                    }
                    if receiver.changed().await.is_err() {
                        return;
                    }
                }
            });
            let mut futures: Vec<Pin<Box<dyn Future<Output = ()> + Send + '_>>> = vec![own];
            futures.extend(self.parents.iter().map(Self::cancelled));
            std::future::poll_fn(move |cx| {
                for future in &mut futures {
                    if future.as_mut().poll(cx).is_ready() {
                        return std::task::Poll::Ready(());
                    }
                }
                std::task::Poll::Pending
            })
            .await
        })
    }
}
pub type ResolveFuture = Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>, ()>> + Send>>;
pub trait Resolver: Send + Sync {
    fn resolve(&self, host: String, port: u16, maximum: usize) -> ResolveFuture;
}
pub struct SystemResolver {
    slots: Arc<tokio::sync::Semaphore>,
}
impl SystemResolver {
    pub fn new(maximum_queries: usize) -> Result<Self, crate::HostError> {
        if maximum_queries == 0 || maximum_queries > tokio::sync::Semaphore::MAX_PERMITS {
            return Err(rava_services::configuration::ConfigError::bounds(
                "maximum_dns_queries",
                1,
                tokio::sync::Semaphore::MAX_PERMITS as u64,
                Some(maximum_queries as u64),
            )
            .into());
        }
        Ok(Self {
            slots: Arc::new(tokio::sync::Semaphore::new(maximum_queries)),
        })
    }
}
impl Default for SystemResolver {
    fn default() -> Self {
        Self::new(4).expect("positive default DNS bound")
    }
}
impl Resolver for SystemResolver {
    fn resolve(&self, host: String, port: u16, maximum: usize) -> ResolveFuture {
        let slot = self.slots.clone().try_acquire_owned();
        Box::pin(async move {
            let slot = slot.map_err(|_| ())?;
            tokio::task::spawn_blocking(move || {
                let _slot = slot;
                (host.as_str(), port)
                    .to_socket_addrs()
                    .map(|a| a.take(maximum.saturating_add(1)).collect())
                    .map_err(|_| ())
            })
            .await
            .map_err(|_| ())?
        })
    }
}
#[derive(Clone)]
pub struct TransportPolicy {
    pub private_addresses: BTreeSet<IpAddr>,
    pub additional_roots: Vec<Vec<u8>>,
    pub maximum_credential_bytes: usize,
    pub maximum_header_bytes: usize,
    pub maximum_addresses: usize,
    pub maximum_concurrent_requests: usize,
    pub resolver: Arc<dyn Resolver>,
}
impl fmt::Debug for TransportPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportPolicy")
            .field("private_addresses", &self.private_addresses)
            .field("additional_roots", &self.additional_roots.len())
            .field(
                "maximum_concurrent_requests",
                &self.maximum_concurrent_requests,
            )
            .finish_non_exhaustive()
    }
}
impl Default for TransportPolicy {
    fn default() -> Self {
        Self {
            private_addresses: BTreeSet::new(),
            additional_roots: vec![],
            maximum_credential_bytes: 65_536,
            maximum_header_bytes: 32_768,
            maximum_addresses: 64,
            maximum_concurrent_requests: 32,
            resolver: Arc::new(SystemResolver::default()),
        }
    }
}
impl TransportPolicy {
    pub fn validate(&self) -> Result<(), crate::HostError> {
        for (name, value) in [
            ("maximum_credential_bytes", self.maximum_credential_bytes),
            ("maximum_header_bytes", self.maximum_header_bytes),
            ("maximum_addresses", self.maximum_addresses),
            (
                "maximum_concurrent_requests",
                self.maximum_concurrent_requests,
            ),
        ] {
            if value == 0 {
                return Err(rava_services::configuration::ConfigError::bounds(
                    name,
                    1,
                    usize::MAX as u64,
                    Some(0),
                )
                .into());
            }
        }
        for (index, cert) in self.additional_roots.iter().enumerate() {
            reqwest::Certificate::from_pem(cert).map_err(|_| {
                rava_services::configuration::ConfigError::constraint(
                    &format!("additional_roots.{index}"),
                    "tls-certificate",
                    "Supply a valid PEM TLS root certificate.",
                )
            })?;
        }
        Ok(())
    }
    pub fn allows_address(&self, address: IpAddr) -> bool {
        let address = normalize(address);
        public_address(address)
            || self
                .private_addresses
                .iter()
                .copied()
                .map(normalize)
                .any(|a| a == address)
    }
}
fn normalize(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(a) => a.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(address),
        _ => address,
    }
}
/// Conservative public-unicast destination profile; private routes need explicit host authority.
pub fn public_address(address: IpAddr) -> bool {
    match normalize(address) {
        IpAddr::V4(a) => {
            let [x, y, z, _] = a.octets();
            !(x == 0
                || x == 10
                || x == 127
                || x >= 224
                || x == 100 && (64..=127).contains(&y)
                || x == 169 && y == 254
                || x == 172 && (16..=31).contains(&y)
                || x == 192 && (y == 168 || y == 0 && (z == 0 || z == 2) || y == 88 && z == 99)
                || x == 198 && (y == 18 || y == 19 || y == 51 && z == 100)
                || x == 203 && y == 0 && z == 113)
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            (s[0] & 0xe000) == 0x2000
                && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8)
                    || s[0] == 0x2002
                    || s[0] == 0x3fff)
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportIssue {
    Denied,
    Revoked,
    InvalidRequest,
    RequestTooLarge,
    ResponseTooLarge,
    HeaderTooLarge,
    Busy,
    Unavailable,
    InvalidResponse,
    Redirected,
    UnsupportedEncoding,
    Cancelled,
    DeadlineExceeded,
}
#[derive(Clone, PartialEq, Eq)]
pub struct WireResponse {
    pub status: u16,
    pub headers: BTreeMap<String, Vec<String>>,
    pub body: Vec<u8>,
}
impl fmt::Debug for WireResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireResponse")
            .field("status", &self.status)
            .field("header_names", &self.headers.keys().collect::<Vec<_>>())
            .field("body_bytes", &self.body.len())
            .finish()
    }
}
#[derive(Debug)]
pub struct TransportError {
    pub issue: TransportIssue,
    pub commitment: CommitState,
    pub partial: Option<Box<WireResponse>>,
}
impl TransportError {
    fn before(issue: TransportIssue) -> Self {
        Self {
            issue,
            commitment: CommitState::NotSubmitted,
            partial: None,
        }
    }
}
pub struct WireRequest {
    pub body: Vec<u8>,
    pub content_type: String,
    pub idempotency_key: Option<String>,
}
impl fmt::Debug for WireRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireRequest")
            .field("body_bytes", &self.body.len())
            .field("keyed", &self.idempotency_key.is_some())
            .finish_non_exhaustive()
    }
}
#[derive(Debug)]
pub(crate) struct Executor {
    handle: tokio::runtime::Handle,
    shutdown: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}
impl Executor {
    pub(crate) fn start() -> Result<Self, ()> {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("rava-service-io".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .max_blocking_threads(4)
                    .build()
                {
                    Ok(r) => r,
                    Err(_) => {
                        let _ = ready_tx.send(Err(()));
                        return;
                    }
                };
                if ready_tx.send(Ok(rt.handle().clone())).is_err() {
                    return;
                }
                rt.block_on(async {
                    let _ = shutdown_rx.await;
                });
                rt.shutdown_timeout(Duration::from_millis(100));
            })
            .map_err(|_| ())?;
        let handle = ready_rx.recv().map_err(|_| ())??;
        Ok(Self {
            handle,
            shutdown: Mutex::new(Some(shutdown_tx)),
            thread: Mutex::new(Some(thread)),
        })
    }
    /// Start work that outlives the call, such as a streamed body.
    pub(crate) fn spawn<F>(&self, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.handle.spawn(future);
    }
    pub(crate) fn run_task<F, T>(&self, future: F) -> Result<T, ()>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        self.handle.spawn(async move {
            let _ = sender.send(future.await);
        });
        receiver.recv().map_err(|_| ())
    }
    fn run<F>(&self, future: F) -> Result<WireResponse, TransportError>
    where
        F: Future<Output = Result<WireResponse, TransportError>> + Send + 'static,
    {
        self.run_task(future).unwrap_or({
            Err(TransportError {
                issue: TransportIssue::Unavailable,
                commitment: CommitState::Unknown,
                partial: None,
            })
        })
    }
}
impl Drop for Executor {
    fn drop(&mut self) {
        if let Ok(sender) = self.shutdown.get_mut()
            && let Some(sender) = sender.take()
        {
            let _ = sender.send(());
        }
        if let Ok(thread) = self.thread.get_mut()
            && let Some(thread) = thread.take()
        {
            let _ = thread.join();
        }
    }
}
struct Admission(Arc<AtomicUsize>);
impl Drop for Admission {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
struct NoDns;
impl reqwest::dns::Resolve for NoDns {
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async { Err(std::io::Error::other("unplanned DNS query").into()) })
    }
}
impl Host {
    /// Execute one compiled adapter request; called by typed operation adapters, never source HTTP syntax.
    pub fn dispatch_provider(
        &self,
        provider: ProviderHandle,
        request: WireRequest,
        cancellation: Cancellation,
    ) -> Result<WireResponse, TransportError> {
        self.dispatch_provider_bounded(provider, request, cancellation, Instant::now(), usize::MAX)
    }
    pub(crate) fn dispatch_provider_bounded(
        &self,
        provider: ProviderHandle,
        request: WireRequest,
        cancellation: Cancellation,
        started: Instant,
        maximum_response: usize,
    ) -> Result<WireResponse, TransportError> {
        self.dispatch_provider_step(
            provider,
            request,
            cancellation,
            started,
            maximum_response,
            ProtocolStep::Execute,
        )
    }
    pub(crate) fn dispatch_provider_step(
        &self,
        provider: ProviderHandle,
        request: WireRequest,
        cancellation: Cancellation,
        started: Instant,
        maximum_response: usize,
        step: ProtocolStep,
    ) -> Result<WireResponse, TransportError> {
        use TransportIssue::*;
        self.validate_provider(provider)
            .map_err(|_| TransportError::before(Denied))?;
        if cancellation.is_cancelled() {
            return Err(TransportError::before(Cancelled));
        }
        let state = self
            .providers
            .states
            .get(&provider.grant.index)
            .ok_or_else(|| TransportError::before(Denied))?
            .clone();
        let policy = self.providers.policy.clone();
        let configuration = self
            .provider_configuration(provider)
            .map_err(|_| TransportError::before(Denied))?;
        let target = rava_services::routes::target(&configuration, &step)
            .map_err(|_| TransportError::before(InvalidRequest))?;
        if target.method == "GET" && !request.body.is_empty() {
            return Err(TransportError::before(InvalidRequest));
        }

        if request.body.len() > state.request.maximum_bytes {
            return Err(TransportError::before(RequestTooLarge));
        }
        if request.content_type.is_empty()
            || request.content_type.len() > policy.maximum_header_bytes
            || request
                .content_type
                .bytes()
                .any(|b| !(0x20..=0x7e).contains(&b))
            || HeaderValue::from_str(&request.content_type).is_err()
        {
            return Err(TransportError::before(InvalidRequest));
        }
        if let Some(key) = &request.idempotency_key
            && (provider.kind != ServiceKind::Mail
                || key.is_empty()
                || key.len() > 256
                || !key.bytes().all(|b| (0x21..=0x7e).contains(&b)))
        {
            return Err(TransportError::before(InvalidRequest));
        }
        let credential_bytes = {
            let secret = state
                .secret
                .lock()
                .map_err(|_| TransportError::before(Denied))?;
            secret
                .as_ref()
                .map_err(|_| TransportError::before(Denied))?
                .as_ref()
                .ok_or_else(|| TransportError::before(Denied))?
                .len()
        };
        let mut header_bytes = 512usize;
        for count in [
            credential_bytes,
            request.content_type.len(),
            request.idempotency_key.as_ref().map_or(0, String::len),
            state.request.origins.first().map_or(0, String::len),
            target.path.len(),
            target
                .headers
                .iter()
                .map(|(k, v)| k.len() + v.len() + 4)
                .sum(),
        ] {
            header_bytes = header_bytes
                .checked_add(count)
                .ok_or_else(|| TransportError::before(HeaderTooLarge))?;
        }
        if header_bytes > policy.maximum_header_bytes {
            return Err(TransportError::before(HeaderTooLarge));
        }
        let deadline = started
            .checked_add(Duration::from_nanos(state.request.timeout_nanoseconds))
            .ok_or_else(|| TransportError::before(InvalidRequest))?;
        // The call total is spent here, once every check before dispatch has passed; a call
        // refused earlier spends nothing. A spent total refuses the call as unauthorized.
        if let Some(calls) = state.calls.get()
            && !calls.charge(1)
        {
            return Err(TransportError::before(Denied));
        }
        self.providers
            .active
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                n.checked_add(1)
                    .filter(|next| *next <= policy.maximum_concurrent_requests)
            })
            .map_err(|_| TransportError::before(Busy))?;
        let admission = Admission(self.providers.active.clone());
        let executor = self
            .providers
            .executor
            .get_or_init(Executor::start)
            .as_ref()
            .map_err(|_| TransportError::before(Unavailable))?;
        executor.run(async move {
            let _admission = admission;
            execute(
                state,
                target,
                request,
                policy,
                cancellation,
                deadline,
                maximum_response,
            )
            .await
        })
    }
    pub fn active_provider_requests(&self) -> usize {
        self.providers.active.load(Ordering::Acquire)
    }
}
async fn execute(
    state: Arc<ProviderState>,
    target: Target,
    request: WireRequest,
    policy: Arc<TransportPolicy>,
    cancel: Cancellation,
    deadline: Instant,
    maximum_response: usize,
) -> Result<WireResponse, TransportError> {
    use TransportIssue::*;
    let dispatched = AtomicBool::new(false);
    let mut partial = None;
    let result = tokio::select! {
        biased;
        _=state.revoked.cancelled()=>Err(Revoked),
        _=cancel.cancelled()=>Err(Cancelled),
        _=tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))=>Err(DeadlineExceeded),
        result=perform(&state,target,request,ResponsePolicy{transport:&policy,maximum_bytes:maximum_response.min(state.request.maximum_bytes)},deadline,&dispatched,&mut partial)=>result,
    };
    match result {
        Ok(()) => partial.ok_or_else(|| TransportError::before(InvalidResponse)),
        Err(issue) => Err(TransportError {
            issue,
            commitment: if dispatched.load(Ordering::Acquire) {
                CommitState::Unknown
            } else {
                CommitState::NotSubmitted
            },
            partial: partial.map(Box::new),
        }),
    }
}
struct ResponsePolicy<'a> {
    transport: &'a TransportPolicy,
    maximum_bytes: usize,
}
async fn perform(
    state: &ProviderState,
    target: Target,
    request: WireRequest,
    response_policy: ResponsePolicy<'_>,
    deadline: Instant,
    dispatched: &AtomicBool,
    partial: &mut Option<WireResponse>,
) -> Result<(), TransportIssue> {
    use TransportIssue::*;
    let policy = response_policy.transport;
    let origin = state.request.origins.first().ok_or(Denied)?;
    let url = url::Url::parse(&format!("{}{}", origin, target.path)).map_err(|_| Denied)?;
    let host = match url.host().ok_or(Denied)? {
        url::Host::Domain(s) => s.to_owned(),
        url::Host::Ipv4(a) => a.to_string(),
        url::Host::Ipv6(a) => a.to_string(),
    };
    let port = url.port_or_known_default().ok_or(Denied)?;
    let addresses = match url.host().ok_or(Denied)? {
        url::Host::Ipv4(a) => vec![SocketAddr::new(a.into(), port)],
        url::Host::Ipv6(a) => vec![SocketAddr::new(a.into(), port)],
        url::Host::Domain(_) => policy
            .resolver
            .resolve(host.clone(), port, policy.maximum_addresses)
            .await
            .map_err(|_| Unavailable)?,
    };
    if addresses.is_empty()
        || addresses.len() > policy.maximum_addresses
        || addresses
            .iter()
            .any(|a| a.port() != port || !policy.allows_address(a.ip()))
    {
        return Err(Denied);
    }
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or(DeadlineExceeded)?;
    let mut builder = Client::builder()
        .use_rustls_tls()
        .http1_only()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .referer(false)
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .pool_max_idle_per_host(0)
        .timeout(remaining)
        .connect_timeout(remaining)
        .dns_resolver(Arc::new(NoDns))
        .resolve_to_addrs(&host, &addresses);
    for certificate in &policy.additional_roots {
        builder = builder
            .add_root_certificate(reqwest::Certificate::from_pem(certificate).map_err(|_| Denied)?);
    }
    let client = builder.build().map_err(|_| Unavailable)?;
    let authorization = {
        let guard = state.secret.lock().map_err(|_| Denied)?;
        guard
            .as_ref()
            .map_err(|_| Denied)?
            .as_ref()
            .ok_or(Denied)?
            .authorization(target.authentication)
            .map_err(|_| InvalidRequest)?
    };
    let mut http = client
        .request(
            reqwest::Method::from_bytes(target.method.as_bytes()).map_err(|_| InvalidRequest)?,
            url,
        )
        .header(target.authentication.header(), authorization)
        .header(CONTENT_TYPE, request.content_type)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .body(request.body);
    for (name, value) in target.headers {
        http = http.header(name, value);
    }
    if let Some(key) = request.idempotency_key {
        let mut v = HeaderValue::from_str(&key).map_err(|_| InvalidRequest)?;
        v.set_sensitive(true);
        http = http.header("idempotency-key", v);
    }
    if state.revoked.is_cancelled() {
        return Err(Revoked);
    }
    dispatched.store(true, Ordering::Release);
    let mut response = http.send().await.map_err(|e| {
        if e.is_connect() {
            dispatched.store(false, Ordering::Release);
        }
        if e.is_timeout() {
            DeadlineExceeded
        } else if e.is_connect() {
            Unavailable
        } else {
            InvalidResponse
        }
    })?;
    *partial = Some(WireResponse {
        status: response.status().as_u16(),
        headers: BTreeMap::new(),
        body: vec![],
    });
    let mut bytes = 0usize;
    for (name, value) in response.headers() {
        bytes = bytes
            .checked_add(name.as_str().len())
            .and_then(|n| n.checked_add(value.len() + 4))
            .ok_or(HeaderTooLarge)?;
        if bytes > policy.maximum_header_bytes {
            return Err(HeaderTooLarge);
        }
    }
    let retained = partial.as_mut().ok_or(InvalidResponse)?;
    for (name, value) in response.headers() {
        if [
            "content-type",
            "content-length",
            "retry-after",
            "x-request-id",
            "request-id",
            "dg-request-id",
            "x-goog-request-id",
        ]
        .contains(&name.as_str())
        {
            retained
                .headers
                .entry(name.to_string())
                .or_default()
                .push(value.to_str().map_err(|_| InvalidResponse)?.to_owned());
        }
    }
    if response.status().is_redirection() {
        return Err(Redirected);
    }
    for encoding in response.headers().get_all(CONTENT_ENCODING) {
        if !encoding.as_bytes().eq_ignore_ascii_case(b"identity") {
            return Err(UnsupportedEncoding);
        }
    }
    if let Some(n) = response.headers().get(CONTENT_LENGTH) {
        let n = n
            .to_str()
            .map_err(|_| InvalidResponse)?
            .parse::<u64>()
            .map_err(|_| InvalidResponse)?;
        if u128::from(n) > response_policy.maximum_bytes as u128 {
            return Err(ResponseTooLarge);
        }
    }
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        if e.is_timeout() {
            DeadlineExceeded
        } else {
            InvalidResponse
        }
    })? {
        let body = &mut retained.body;
        let remaining = response_policy.maximum_bytes.saturating_sub(body.len());
        let count = chunk.len().min(remaining);
        let needed = body.len().checked_add(count).ok_or(ResponseTooLarge)?;
        if needed > body.capacity() {
            let capacity = body
                .capacity()
                .max(1024)
                .saturating_mul(2)
                .max(needed)
                .min(response_policy.maximum_bytes);
            body.try_reserve_exact(capacity - body.len())
                .map_err(|_| ResponseTooLarge)?;
        }
        body.extend_from_slice(&chunk[..count]);
        if count < chunk.len() {
            return Err(ResponseTooLarge);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dns_permits_bound_pending_queries_and_release_on_drop() {
        let resolver = SystemResolver::new(1).unwrap();
        let first = resolver.resolve("127.0.0.1".into(), 443, 4);
        assert_eq!(resolver.slots.available_permits(), 0);
        let denied = resolver.resolve("127.0.0.1".into(), 443, 4);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        assert!(rt.block_on(denied).is_err());
        drop(first);
        assert_eq!(resolver.slots.available_permits(), 1);
        assert!(
            rt.block_on(resolver.resolve("127.0.0.1".into(), 443, 4))
                .is_ok()
        );
        assert_eq!(resolver.slots.available_permits(), 1);
        assert!(SystemResolver::new(0).is_err());
    }
}
