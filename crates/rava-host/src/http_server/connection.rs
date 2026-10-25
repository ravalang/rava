use super::{
    Answer, Arrived, Reply, Request, RequestContext, ServerIssue, Shared, StopReason,
    budget::Reservation, wire,
};
use crate::{http_policy::Method, http_server_policy::HttpServerPolicy, transport::Cancellation};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, service::service_fn};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use rustls::pki_types::pem::PemObject;
use std::{
    convert::Infallible,
    future::Future,
    io::{self, Read},
    net::SocketAddr,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Instant,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpListener,
    sync::oneshot,
};

const FRAME: usize = 16 * 1024;
const CONNECTION_WINDOW: usize = 64 * 1024;
const TLS_FILE_MAXIMUM: u64 = 1024 * 1024;

pub(super) fn tls_config(
    policy: &HttpServerPolicy,
) -> Result<Option<Arc<rustls::ServerConfig>>, ServerIssue> {
    let Some(files) = &policy.tls else {
        return Ok(None);
    };
    let read = |path: &std::path::Path| -> Result<zeroize::Zeroizing<Vec<u8>>, ServerIssue> {
        let file = std::fs::File::open(path).map_err(|_| ServerIssue::InvalidTls)?;
        if !file
            .metadata()
            .map_err(|_| ServerIssue::InvalidTls)?
            .is_file()
        {
            return Err(ServerIssue::InvalidTls);
        }
        let mut bytes = zeroize::Zeroizing::new(Vec::new());
        file.take(TLS_FILE_MAXIMUM + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ServerIssue::InvalidTls)?;
        if bytes.len() as u64 > TLS_FILE_MAXIMUM {
            return Err(ServerIssue::InvalidTls);
        }
        Ok(bytes)
    };
    let certificate = read(&files.certificate)?;
    let key = read(&files.key)?;
    let chain = rustls::pki_types::CertificateDer::pem_slice_iter(&certificate)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ServerIssue::InvalidTls)?;
    if chain.is_empty() || chain.len() > 32 {
        return Err(ServerIssue::InvalidTls);
    }
    let key = rustls::pki_types::PrivateKeyDer::from_pem_slice(&key)
        .map_err(|_| ServerIssue::InvalidTls)?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| ServerIssue::InvalidTls)?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|_| ServerIssue::InvalidTls)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    // Each connection has a bounded plaintext record buffer, accounted in its reservation.
    config.max_fragment_size = Some(FRAME);
    Ok(Some(Arc::new(config)))
}

/// Includes the H1 read buffer, header metadata and TLS records even for plain listeners.
fn connection_bytes(policy: &HttpServerPolicy) -> Option<usize> {
    policy
        .limits
        .header_fields
        .checked_mul(128)?
        .checked_add(policy.limits.header_bytes.max(8192))?
        .checked_add(4 * FRAME)
}
fn h2_bytes(policy: &HttpServerPolicy) -> Option<usize> {
    let per_stream = policy
        .limits
        .header_bytes
        .checked_add(policy.limits.header_fields.checked_mul(128)?)?
        .checked_add(2 * FRAME)?;
    per_stream
        .checked_mul(policy.limits.h2_streams as usize)?
        .checked_add(CONNECTION_WINDOW + 8192)
}

pub(super) async fn listen(
    listener: TcpListener,
    shared: Arc<Shared>,
    tls: Option<Arc<rustls::ServerConfig>>,
) {
    let _listening = Listening(shared.clone());
    loop {
        let accepted = tokio::select! { biased;
            _ = shared.stop.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, peer)) = accepted else {
            shared.stop(StopReason::Unavailable);
            return;
        };
        if !shared.policy.allows_peer(peer.ip()) {
            continue;
        }
        let Some(slot) = shared.connections.reserve(1) else {
            continue;
        };
        let Some(bytes) =
            connection_bytes(&shared.policy).and_then(|size| shared.bytes.reserve(size))
        else {
            continue;
        };
        let shared = shared.clone();
        let tls = tls.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let _ = stream.set_nodelay(true);
            if let Some(config) = tls {
                let acceptor = tokio_rustls::TlsAcceptor::from(config);
                let accepted = tokio::select! { biased;
                    _ = shared.stop.cancelled() => return,
                    accepted = tokio::time::timeout(shared.policy.limits.header_timeout, acceptor.accept(stream)) => accepted,
                };
                if let Ok(Ok(stream)) = accepted {
                    let h2 = stream.get_ref().1.alpn_protocol() == Some(b"h2".as_slice());
                    serve_connection(stream, peer, shared, bytes, h2).await;
                }
            } else {
                serve_connection(stream, peer, shared, bytes, false).await;
            }
        });
    }
}

struct TimedIo<T> {
    inner: T,
    idle: Pin<Box<tokio::time::Sleep>>,
    duration: std::time::Duration,
}
impl<T> TimedIo<T> {
    fn new(inner: T, duration: std::time::Duration) -> Self {
        Self {
            inner,
            idle: Box::pin(tokio::time::sleep(duration)),
            duration,
        }
    }
    fn activity(&mut self) {
        self.idle
            .as_mut()
            .reset(tokio::time::Instant::now() + self.duration);
    }
    fn timed_out(&mut self, cx: &mut Context<'_>) -> bool {
        self.idle.as_mut().poll(cx).is_ready()
    }
}
impl<T: AsyncRead + Unpin> AsyncRead for TimedIo<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.timed_out(cx) {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        if buf.filled().len() > before {
            self.activity();
        }
        result
    }
}
impl<T: AsyncWrite + Unpin> AsyncWrite for TimedIo<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.timed_out(cx) {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        let result = Pin::new(&mut self.inner).poll_write(cx, bytes);
        if matches!(result, Poll::Ready(Ok(1..))) {
            self.activity();
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.timed_out(cx) {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

async fn serve_connection<T: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    stream: T,
    peer: SocketAddr,
    shared: Arc<Shared>,
    mut bytes: Reservation,
    h2: bool,
) {
    let io = TokioIo::new(TimedIo::new(stream, shared.policy.limits.idle_timeout));
    let handler = shared.clone();
    let service = service_fn(move |request| dispatch(request, peer, handler.clone()));
    let limits = &shared.policy.limits;
    if h2 {
        if !h2_bytes(&shared.policy).is_some_and(|size| bytes.grow(size)) {
            return;
        }
        let mut builder = hyper::server::conn::http2::Builder::new(TokioExecutor::new());
        builder
            .timer(TokioTimer::new())
            .adaptive_window(false)
            .initial_stream_window_size(FRAME as u32)
            .initial_connection_window_size(CONNECTION_WINDOW as u32)
            .max_frame_size(FRAME as u32)
            .max_concurrent_streams(limits.h2_streams)
            .max_header_list_size(u32::try_from(limits.header_bytes).unwrap_or(u32::MAX))
            .header_table_size(4096)
            .max_send_buf_size(FRAME)
            .max_pending_accept_reset_streams(limits.h2_streams as usize)
            .max_local_error_reset_streams(limits.h2_streams as usize)
            .auto_date_header(false);
        let connection = builder.serve_connection(io, service);
        tokio::pin!(connection);
        tokio::select! { biased;
            _ = shared.force.cancelled() => return,
            _ = shared.stop.cancelled() => connection.as_mut().graceful_shutdown(),
            _ = &mut connection => return,
        }
        tokio::select! { _ = shared.force.cancelled() => (), _ = &mut connection => () }
    } else {
        let mut builder = hyper::server::conn::http1::Builder::new();
        builder
            .timer(TokioTimer::new())
            .header_read_timeout(limits.header_timeout)
            .max_headers(limits.header_fields)
            .max_header_size(limits.header_bytes)
            .max_buf_size(limits.header_bytes.max(8192))
            .keep_alive(true)
            .half_close(false)
            .allow_multiple_spaces_in_request_line_delimiters(false)
            .ignore_invalid_headers(false)
            .auto_date_header(false);
        let connection = builder.serve_connection(io, service);
        tokio::pin!(connection);
        tokio::select! { biased;
            _ = shared.force.cancelled() => return,
            _ = shared.stop.cancelled() => connection.as_mut().graceful_shutdown(),
            _ = &mut connection => return,
        }
        tokio::select! { _ = shared.force.cancelled() => (), _ = &mut connection => () }
    }
}

struct Listening(Arc<Shared>);
impl Drop for Listening {
    fn drop(&mut self) {
        self.0
            .listening
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        self.0.changed.notify_all();
    }
}
struct CancelOnDrop(Cancellation);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
struct Receiving(Arc<Shared>);
impl Drop for Receiving {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.receiving -= 1;
        self.0.changed.notify_all();
    }
}
struct OwnedBody {
    bytes: Vec<u8>,
    _reservation: Reservation,
}
impl AsRef<[u8]> for OwnedBody {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

fn failure(status: u16, version: http::Version) -> hyper::Response<Full<Bytes>> {
    let mut response = hyper::Response::new(Full::new(Bytes::new()));
    *response.status_mut() = http::StatusCode::from_u16(status).expect("fixed status");
    if version != http::Version::HTTP_2 {
        response.headers_mut().insert(
            http::header::CONNECTION,
            http::HeaderValue::from_static("close"),
        );
    }
    response
}

async fn dispatch(
    request: hyper::Request<Incoming>,
    peer: SocketAddr,
    shared: Arc<Shared>,
) -> Result<hyper::Response<Full<Bytes>>, Infallible> {
    let version = request.version();
    let fail = |status| Ok(failure(status, version));
    if shared.stop.is_cancelled() {
        return fail(503);
    }
    let limits = &shared.policy.limits;
    let Some(method) = Method::parse(request.method().as_str()) else {
        return fail(501);
    };
    if request.headers().contains_key(http::header::UPGRADE) {
        return fail(400);
    }
    if version != http::Version::HTTP_2
        && (request.uri().scheme().is_some()
            || request.uri().authority().is_some()
            || (version == http::Version::HTTP_11
                && request.headers().get_all(http::header::HOST).iter().count() != 1))
    {
        return fail(400);
    }
    if request
        .headers()
        .get(http::header::EXPECT)
        .is_some_and(|value| !value.as_bytes().eq_ignore_ascii_case(b"100-continue"))
    {
        return fail(417);
    }
    let header_bytes = request.headers().iter().try_fold(
        request.uri().to_string().len(),
        |total, (name, value)| {
            total
                .checked_add(name.as_str().len())?
                .checked_add(value.as_bytes().len())?
                .checked_add(4)
        },
    );
    if request.headers().len() > limits.header_fields
        || header_bytes.is_none_or(|size| size > limits.header_bytes)
    {
        return fail(431);
    }
    if request
        .headers()
        .get(http::header::CONTENT_LENGTH)
        .is_some_and(|value| {
            value
                .to_str()
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .is_none_or(|size| size > limits.request_bytes as u64)
        })
    {
        return fail(413);
    }
    let Some(slot) = shared.requests.reserve(1) else {
        return fail(503);
    };
    let query_pairs = request.uri().query().map_or(0, |query| {
        query.split('&').filter(|part| !part.is_empty()).count()
    });
    let initial = header_bytes
        .unwrap()
        .checked_mul(2)
        .and_then(|n| n.checked_add(query_pairs.checked_mul(128)?))
        .and_then(|n| n.checked_add(limits.header_fields.checked_mul(128)?));
    let Some(mut bytes) = initial.and_then(|size| shared.bytes.reserve(size)) else {
        return fail(503);
    };
    let (path, query) = match wire::target(request.uri()) {
        Ok(target) => target,
        Err(_) => return fail(400),
    };
    let started = Instant::now();
    let (id, maximum) = {
        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.stopped
            || state.queue.len() >= limits.pending_requests
            || limits
                .maximum_requests
                .is_some_and(|n| state.report.accepted >= n)
        {
            state.report.refused = state.report.refused.saturating_add(1);
            return fail(503);
        }
        let Some(id) = state.report.accepted.checked_add(1) else {
            return fail(503);
        };
        if !shared.totals.charge(1) {
            drop(state);
            shared.stop(StopReason::MaximumRequests);
            return fail(503);
        }
        state.report.accepted = id;
        state.receiving += 1;
        (id, shared.totals.available() == 0)
    };
    let receiving = Receiving(shared.clone());
    if maximum {
        shared.stop(StopReason::MaximumRequests);
    }
    let cancellation = Cancellation::linked(vec![shared.force.clone()]);
    let _cancel = CancelOnDrop(cancellation.clone());
    let context = RequestContext {
        id,
        deadline: started + limits.request_timeout,
        cancellation,
    };
    let (parts, mut incoming) = request.into_parts();
    let mut headers = parts
        .headers
        .iter()
        .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
        .collect::<Vec<_>>();
    let gzip = wire::accepts_gzip(&headers);
    let mut body = Vec::new();
    let body_deadline =
        tokio::time::Instant::from_std(context.deadline.min(started + limits.body_timeout));
    loop {
        let frame = tokio::select! { biased;
            _ = context.cancellation.cancelled() => return fail(503),
            _ = tokio::time::sleep_until(body_deadline) => return fail(408),
            frame = incoming.frame() => frame,
        };
        let Some(frame) = frame else { break };
        let Ok(frame) = frame else { return fail(400) };
        match frame.into_data() {
            Ok(data) => {
                if data.len() > limits.request_bytes.saturating_sub(body.len()) {
                    return fail(413);
                }
                if !bytes.grow(data.len()) || body.try_reserve_exact(data.len()).is_err() {
                    return fail(503);
                }
                body.extend_from_slice(&data);
            }
            Err(frame) => {
                if frame
                    .trailers_ref()
                    .is_some_and(|trailers| !trailers.is_empty())
                {
                    // The buffered request API has no trailer channel. Refuse rather than merging
                    // late security-sensitive values into the initial header collection.
                    return fail(400);
                }
            }
        }
    }
    headers.shrink_to_fit();
    let (sender, receiver) = oneshot::channel();
    let reply = Reply {
        sender: Some(sender),
        shared: shared.clone(),
        context: context.clone(),
        head: method == Method::Head,
        gzip,
        started,
        _request_bytes: bytes,
        _request_slot: slot,
        worker: None,
    };
    let arrived = Arrived {
        request: Request {
            method,
            path,
            query,
            headers,
            body,
            peer,
            context: context.clone(),
        },
        reply,
    };
    {
        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if shared.force.is_cancelled() || state.queue.len() >= limits.pending_requests {
            drop(state);
            drop(arrived);
            return fail(503);
        }
        state.queue.push_back(arrived);
        shared.changed.notify_one();
    }
    drop(receiving);
    let answer = tokio::select! { biased;
        _ = context.cancellation.cancelled() => return fail(503),
        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(context.deadline)) => return fail(503),
        answer = receiver => answer,
    };
    let Ok(Answer { prepared, bytes }) = answer else {
        return fail(503);
    };
    let mut response = hyper::Response::new(Full::new(Bytes::from_owner(OwnedBody {
        bytes: prepared.body,
        _reservation: bytes,
    })));
    *response.status_mut() = prepared.status;
    *response.headers_mut() = prepared.headers;
    Ok(response)
}
