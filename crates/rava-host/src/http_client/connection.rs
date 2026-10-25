//! Origin-specific pools with fresh admitted DNS and an IP-pinned connector.
use super::*;
use hyper_util::{
    client::legacy::{
        Client as HyperClient,
        connect::{Connected, Connection},
    },
    rt::{TokioExecutor, TokioIo, TokioTimer},
};
use rustls::pki_types::pem::PemObject;
use std::{
    collections::BTreeMap,
    future::Future,
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    sync::{OwnedSemaphorePermit, Semaphore},
};
use tower_service::Service;

type Backend = HyperClient<Connector, reqwest::Body>;
type Closed = Pin<Box<dyn Future<Output = ()> + Send>>;
#[derive(Debug)]
struct ProxyRefused;
impl std::fmt::Display for ProxyRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Proxy refused the pinned tunnel")
    }
}
impl std::error::Error for ProxyRefused {}
struct Connecting(tokio::task::JoinHandle<()>);
impl Drop for Connecting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn connection_issue(error: &(dyn std::error::Error + 'static)) -> Option<HttpIssue> {
    let mut source = Some(error);
    while let Some(error) = source {
        if error.downcast_ref::<ProxyRefused>().is_some() {
            return Some(HttpIssue::ProxyRefused);
        }
        if let Some(io) = error.downcast_ref::<io::Error>() {
            if io.kind() == io::ErrorKind::TimedOut {
                return Some(HttpIssue::DeadlineExceeded);
            }
            if io.kind() == io::ErrorKind::Interrupted {
                return Some(HttpIssue::Denied);
            }
            if let Some(inner) = io.get_ref()
                && let Some(issue) = connection_issue(inner)
            {
                return Some(issue);
            }
        }
        source = error.source();
    }
    None
}
trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Both pool and current responses hold this lease. Eviction only selects idle leases.
struct Lease {
    close: Cancellation,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.close.cancel();
    }
}
struct Entry {
    client: Backend,
    lease: Arc<Lease>,
    touched: Instant,
}
#[derive(Default)]
pub(super) struct Pool {
    entries: BTreeMap<String, Entry>,
}
impl Pool {
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
#[derive(Clone)]
pub(super) struct Client {
    backend: Backend,
    lease: Arc<Lease>,
    decompress: bool,
    encoded_maximum: u64,
}
pub(super) struct RequestBuilder {
    client: Client,
    request: http::request::Builder,
    body: reqwest::Body,
}
impl Client {
    pub fn request(&self, method: http::Method, url: url::Url) -> RequestBuilder {
        RequestBuilder {
            client: self.clone(),
            request: http::Request::builder().method(method).uri(url.as_str()),
            body: reqwest::Body::from(Vec::new()),
        }
    }
}
impl RequestBuilder {
    pub fn header(mut self, name: &str, value: HeaderValue) -> Self {
        self.request = self.request.header(name, value);
        self
    }
    pub fn body(mut self, body: impl Into<reqwest::Body>) -> Self {
        self.body = body.into();
        self
    }
    pub fn decompress(mut self, enabled: bool) -> Self {
        self.client.decompress = enabled;
        self
    }
    pub async fn send(self, dispatched: &AtomicBool) -> Result<super::body::Response, HttpIssue> {
        let head = self.request.method_ref() == Some(&http::Method::HEAD);
        let mut request = self
            .request
            .body(self.body)
            .map_err(|_| HttpIssue::ReservedHeader)?;
        if self.client.decompress
            && !request
                .headers()
                .contains_key(http::header::ACCEPT_ENCODING)
        {
            request.headers_mut().insert(
                http::header::ACCEPT_ENCODING,
                HeaderValue::from_static("gzip, deflate"),
            );
        }
        dispatched.store(true, Ordering::Release);
        let response = self
            .client
            .backend
            .request(request)
            .await
            .map_err(|error| {
                if error.is_connect() {
                    dispatched.store(false, Ordering::Release);
                }
                if let Some(issue) = connection_issue(&error) {
                    issue
                } else if super::tls_error(&error) {
                    HttpIssue::TlsFailure
                } else if error.is_connect() {
                    HttpIssue::Unavailable
                } else {
                    HttpIssue::InvalidResponse
                }
            })?;
        super::body::Response::new(
            response,
            self.client.decompress && !head,
            self.client.encoded_maximum,
            self.client.lease,
        )
    }
}

pub(super) fn client(
    state: &HttpGrantState,
    planned: &Planned,
    mut targets: Vec<SocketAddr>,
    mut proxies: Vec<SocketAddr>,
) -> Result<Client, HttpIssue> {
    targets.sort();
    targets.dedup();
    proxies.sort();
    proxies.dedup();
    let key = format!("{}|{targets:?}|{proxies:?}", planned.origin.text());
    let limits = &state.policy.transport;
    let mut pool = state.pool.lock().map_err(|_| HttpIssue::Unavailable)?;
    pool.entries.retain(|_, entry| {
        Arc::strong_count(&entry.lease) > 1
            || entry.touched.elapsed() < Duration::from_secs(limits.idle_seconds)
    });
    if let Some(entry) = pool.entries.get_mut(&key) {
        entry.touched = Instant::now();
        return Ok(Client {
            backend: entry.client.clone(),
            lease: entry.lease.clone(),
            decompress: limits.decompress,
            encoded_maximum: limits.encoded_response_bytes,
        });
    }
    if pool.entries.len() >= limits.pool_origins || state.connections.available_permits() == 0 {
        let candidate = pool
            .entries
            .iter()
            .filter(|(_, e)| Arc::strong_count(&e.lease) == 1)
            .min_by_key(|(_, e)| e.touched)
            .map(|(key, _)| key.clone());
        if let Some(key) = candidate {
            pool.entries.remove(&key);
        } else {
            return Err(HttpIssue::Busy);
        }
    }
    let close = Cancellation::linked(vec![state.revoked.clone()]);
    let lease = Arc::new(Lease {
        close: close.clone(),
    });
    let connector = Connector {
        targets: Arc::from(targets),
        proxies: Arc::from(proxies),
        host: planned.host.trim_matches(['[', ']']).to_owned(),
        origin: planned.origin.text(),
        tls: if planned.origin.scheme == Scheme::Https {
            Some(tls(state)?)
        } else {
            None
        },
        proxy_credential: state.proxy_credential.clone(),
        connections: state.connections.clone(),
        close,
    };
    let mut builder = HyperClient::builder(TokioExecutor::new());
    builder
        .pool_timer(TokioTimer::new())
        .pool_idle_timeout(Duration::from_secs(limits.idle_seconds))
        .pool_max_idle_per_host(limits.idle_connections)
        .retry_canceled_requests(false)
        .http1_max_buf_size(MAXIMUM_HEADER_BYTES)
        .http1_max_headers(MAXIMUM_HEADER_FIELDS)
        .http2_adaptive_window(false)
        .http2_initial_stream_window_size(64 * 1024)
        .http2_initial_connection_window_size(64 * 1024)
        .http2_max_frame_size(16 * 1024)
        .http2_max_header_list_size(MAXIMUM_HEADER_BYTES as u32)
        .http2_max_send_buf_size(64 * 1024)
        .http2_max_concurrent_reset_streams(32)
        .http2_max_pending_accept_reset_streams(32);
    let backend = builder.build(connector);
    pool.entries.insert(
        key,
        Entry {
            client: backend.clone(),
            lease: lease.clone(),
            touched: Instant::now(),
        },
    );
    Ok(Client {
        backend,
        lease,
        decompress: limits.decompress,
        encoded_maximum: limits.encoded_response_bytes,
    })
}

fn tls(state: &HttpGrantState) -> Result<Arc<rustls::ClientConfig>, HttpIssue> {
    let mut roots = rustls::RootCertStore::empty();
    if let Some(pems) = &state.roots {
        for pem in pems {
            for cert in rustls::pki_types::CertificateDer::pem_slice_iter(pem) {
                roots
                    .add(cert.map_err(|_| HttpIssue::TlsFailure)?)
                    .map_err(|_| HttpIssue::TlsFailure)?;
            }
        }
    } else {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| HttpIssue::TlsFailure)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

#[derive(Clone)]
struct Connector {
    targets: Arc<[SocketAddr]>,
    proxies: Arc<[SocketAddr]>,
    host: String,
    origin: String,
    tls: Option<Arc<rustls::ClientConfig>>,
    proxy_credential: Option<Arc<Secret>>,
    connections: Arc<Semaphore>,
    close: Cancellation,
}
impl Service<http::Uri> for Connector {
    type Response = Wire;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Wire>> + Send>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, uri: http::Uri) -> Self::Future {
        let this = self.clone();
        Box::pin(async move {
            // Every backend is bound to exactly one scheme/host/port and current address set.
            let origin = url::Url::parse(&uri.to_string())
                .ok()
                .and_then(|u| Origin::parse(&u.origin().ascii_serialization()).ok());
            if origin.is_none_or(|o| o.text() != this.origin) {
                return Err(io::Error::other(
                    "HTTP origin differs from the selected connector",
                ));
            }
            let connect = this.connect();
            tokio::select! {
                biased;
                _ = this.close.cancelled() => Err(io::Error::new(io::ErrorKind::Interrupted,"HTTP grant revoked")),
                result = tokio::time::timeout(CONNECT_TIMEOUT,connect) => result.map_err(|_|io::Error::new(io::ErrorKind::TimedOut,"HTTP connection deadline"))?,
            }
        })
    }
}
impl Connector {
    async fn connect(&self) -> io::Result<Wire> {
        let permit = self
            .connections
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| io::Error::other("HTTP connection slots closed"))?;
        let proxy = !self.proxies.is_empty();
        let addresses = if proxy { &self.proxies } else { &self.targets };
        let mut connected = None;
        for address in addresses.iter() {
            if let Ok(stream) = TcpStream::connect(address).await {
                connected = Some(stream);
                break;
            }
        }
        let stream = connected.ok_or_else(|| {
            io::Error::new(io::ErrorKind::ConnectionRefused, "HTTP peer unavailable")
        })?;
        stream.set_nodelay(true)?;
        let mut stream: Box<dyn Stream> = Box::new(stream);
        if proxy {
            // The proxy sees an admitted IP literal, never a hostname to resolve again.
            let target = self
                .targets
                .first()
                .ok_or_else(|| io::Error::other("No admitted HTTP target"))?
                .to_string();
            let mut request = http::Request::builder()
                .method(http::Method::CONNECT)
                .uri(target.as_str())
                .header(http::header::HOST, target.as_str());
            if let Some(secret) = &self.proxy_credential {
                let mut value = HeaderValue::from_str(secret.expose())
                    .map_err(|_| io::Error::other("Invalid proxy credential"))?;
                value.set_sensitive(true);
                request = request.header(http::header::PROXY_AUTHORIZATION, value);
            }
            let mut builder = hyper::client::conn::http1::Builder::new();
            builder
                .max_buf_size(MAXIMUM_HEADER_BYTES)
                .max_headers(MAXIMUM_HEADER_FIELDS);
            let (mut sender, connection) = builder
                .handshake(TokioIo::new(stream))
                .await
                .map_err(io::Error::other)?;
            let _connecting = Connecting(tokio::spawn(async move {
                let _ = connection.with_upgrades().await;
            }));
            let response = sender
                .send_request(
                    request
                        .body(http_body_util::Empty::<bytes::Bytes>::new())
                        .map_err(io::Error::other)?,
                )
                .await
                .map_err(io::Error::other)?;
            if response.status() != http::StatusCode::OK {
                return Err(io::Error::other(ProxyRefused));
            }
            stream = Box::new(TokioIo::new(
                hyper::upgrade::on(response)
                    .await
                    .map_err(io::Error::other)?,
            ));
        }
        let mut h2 = false;
        if let Some(config) = &self.tls {
            let name = rustls::pki_types::ServerName::try_from(self.host.clone())
                .map_err(io::Error::other)?;
            let secured = tokio_rustls::TlsConnector::from(config.clone())
                .connect(name, stream)
                .await?;
            h2 = secured.get_ref().1.alpn_protocol() == Some(b"h2");
            stream = Box::new(secured);
        }
        let close = self.close.clone();
        let closed: Closed = Box::pin(async move { close.cancelled().await });
        Ok(Wire {
            io: TokioIo::new(Revocable {
                stream,
                closed,
                _permit: permit,
            }),
            h2,
        })
    }
}
struct Revocable {
    stream: Box<dyn Stream>,
    closed: Closed,
    _permit: OwnedSemaphorePermit,
}
impl Revocable {
    fn live(&mut self, cx: &mut Context<'_>) -> io::Result<()> {
        if self.closed.as_mut().poll(cx).is_ready() {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "HTTP connection closed",
            ))
        } else {
            Ok(())
        }
    }
}
impl AsyncRead for Revocable {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.live(cx)?;
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl AsyncWrite for Revocable {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.live(cx)?;
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.live(cx)?;
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
struct Wire {
    io: TokioIo<Revocable>,
    h2: bool,
}
impl Connection for Wire {
    fn connected(&self) -> Connected {
        if self.h2 {
            Connected::new().negotiated_h2()
        } else {
            Connected::new()
        }
    }
}
impl hyper::rt::Read for Wire {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}
impl hyper::rt::Write for Wire {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}
