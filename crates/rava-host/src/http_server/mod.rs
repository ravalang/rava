//! Bounded host HTTP serving, shared by native and reference execution.
mod budget;
mod connection;
mod grants;
mod resources;
pub(crate) use grants::HttpServers;
pub use resources::Received;
pub mod routes;
mod wire;

use crate::{
    http_policy::Method,
    http_server_policy::HttpServerPolicy,
    transport::{Cancellation, Executor},
};
use budget::{Budget, Reservation};
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerIssue {
    Denied,
    AddressNotGranted,
    AddressInUse,
    InvalidTls,
    Unavailable,
    Busy,
    InvalidRequest,
    InvalidResponse,
    RequestTooLarge,
    ResponseTooLarge,
    HeadersTooLarge,
    ReservedHeader,
    BodyNotAllowed,
    InvalidRoutes,
    UnsupportedWait,
    DeadlineExceeded,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StopReason {
    #[default]
    Requested,
    MaximumRequests,
    Revoked,
    Signal,
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServeReport {
    pub accepted: u64,
    pub served: u64,
    pub status_classes: [u64; 4],
    pub handler_faults: u64,
    pub cancellations: u64,
    pub refused: u64,
    pub longest: Duration,
    pub reason: StopReason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
    pub compress: bool,
}
impl Response {
    pub fn empty(status: u16) -> Self {
        Self {
            status,
            headers: vec![],
            body: vec![],
            compress: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RequestContext {
    pub id: u64,
    pub deadline: Instant,
    pub cancellation: Cancellation,
}
impl RequestContext {
    pub fn check(&self) -> Result<(), ServerIssue> {
        if self.cancellation.is_cancelled() {
            Err(ServerIssue::Cancelled)
        } else if Instant::now() >= self.deadline {
            Err(ServerIssue::DeadlineExceeded)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
    pub peer: SocketAddr,
    pub context: RequestContext,
}

/// The transport response retains its live byte reservation through the final socket write.
struct Answer {
    prepared: wire::Prepared,
    bytes: Reservation,
}

/// Single-use reply ownership. Dropping an unanswered reply produces a sanitized 503.
pub struct Reply {
    sender: Option<oneshot::Sender<Answer>>,
    shared: Arc<Shared>,
    context: RequestContext,
    head: bool,
    gzip: bool,
    started: Instant,
    _request_bytes: Reservation,
    _request_slot: Reservation,
    worker: Option<Reservation>,
}
impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reply")
            .field("request", &self.context.id)
            .finish_non_exhaustive()
    }
}
impl Reply {
    pub fn respond(mut self, mut response: Response) -> Result<(), ServerIssue> {
        let prepared = (|| {
            self.context.check()?;
            response.compress &= self.shared.policy.compress;
            let limits = &self.shared.policy.limits;
            if response.body.len() > limits.response_bytes {
                return Err(ServerIssue::ResponseTooLarge);
            }
            // Reserve both representations and bounded deflate scratch before allocating it.
            let scratch = if response.compress && self.gzip && response.body.len() >= 1024 {
                1024 * 1024
            } else {
                0
            };
            let size = response
                .body
                .len()
                .checked_mul(2)
                .and_then(|n| n.checked_add(limits.header_bytes))
                .and_then(|n| n.checked_add(scratch))
                .ok_or(ServerIssue::ResponseTooLarge)?;
            let mut bytes = self.shared.bytes.reserve(size).ok_or(ServerIssue::Busy)?;
            let prepared = wire::prepare(
                response,
                limits.response_bytes,
                limits.header_bytes,
                limits.header_fields,
                self.head,
                self.gzip,
                || self.context.check(),
            )?;
            let retained = prepared
                .body
                .len()
                .checked_add(limits.header_bytes)
                .ok_or(ServerIssue::ResponseTooLarge)?;
            bytes.shrink(size.saturating_sub(retained));
            self.context.check()?;
            Ok::<_, ServerIssue>(Answer { prepared, bytes })
        })();
        let answer = match prepared {
            Ok(answer) => answer,
            Err(error) => {
                let cancelled = matches!(
                    error,
                    ServerIssue::Cancelled | ServerIssue::DeadlineExceeded
                );
                self.fallback(if cancelled { 503 } else { 500 }, !cancelled);
                return Err(error);
            }
        };
        let status = answer.prepared.status.as_u16();
        if self
            .sender
            .take()
            .ok_or(ServerIssue::Cancelled)?
            .send(answer)
            .is_err()
        {
            self.shared.record(503, self.started.elapsed(), false, true);
            return Err(ServerIssue::Cancelled);
        }
        self.shared
            .record(status, self.started.elapsed(), false, false);
        Ok(())
    }
    pub fn fault(mut self) {
        self.fallback(500, true);
    }
    fn fallback(&mut self, status: u16, fault: bool) {
        if let Some(sender) = self.sender.take() {
            if let Some(bytes) = self.shared.bytes.reserve(0) {
                let prepared = wire::Prepared {
                    status: http::StatusCode::from_u16(status).expect("fixed status"),
                    headers: http::HeaderMap::new(),
                    body: vec![],
                };
                let _ = sender.send(Answer { prepared, bytes });
            }
            self.shared
                .record(status, self.started.elapsed(), fault, !fault);
        }
    }
}
impl Drop for Reply {
    fn drop(&mut self) {
        self.fallback(503, false);
        self.shared.changed.notify_all();
    }
}

pub struct Arrived {
    pub request: Request,
    pub reply: Reply,
}
// Move the already reserved request on the stack without another heap allocation.
#[allow(clippy::large_enum_variant)]
pub enum Accepted {
    Arrived(Arrived),
    Idle,
    Stopped,
}

struct State {
    queue: VecDeque<Arrived>,
    stopped: bool,
    receiving: usize,
    manual_waiters: usize,
    report: ServeReport,
}
struct Shared {
    policy: HttpServerPolicy,
    state: Mutex<State>,
    changed: Condvar,
    stop: Cancellation,
    force: Cancellation,
    bytes: Budget,
    connections: Budget,
    requests: Budget,
    workers: Budget,
    dispatcher: AtomicBool,
    totals: crate::ledger::Ledgers,
    listening: std::sync::atomic::AtomicUsize,
}
impl Shared {
    fn stop(&self, reason: StopReason) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.stopped {
            state.stopped = true;
            state.report.reason = reason;
            self.stop.cancel();
            self.changed.notify_all();
        }
        if reason == StopReason::Revoked {
            self.force.cancel();
        }
    }
    fn record(&self, status: u16, elapsed: Duration, fault: bool, cancelled: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let report = &mut state.report;
        report.served = report.served.saturating_add(1);
        report.status_classes[usize::from(status / 100 - 2)] =
            report.status_classes[usize::from(status / 100 - 2)].saturating_add(1);
        report.handler_faults = report.handler_faults.saturating_add(u64::from(fault));
        report.cancellations = report.cancellations.saturating_add(u64::from(cancelled));
        report.longest = report.longest.max(elapsed);
    }
}

/// An activated listener set. The executor is owned here, outside its own connection tasks.
pub struct Server {
    shared: Arc<Shared>,
    addresses: Vec<SocketAddr>,
    _executor: Executor,
}
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("addresses", &self.addresses)
            .finish_non_exhaustive()
    }
}
impl Server {
    pub fn bind(policy: HttpServerPolicy) -> Result<Self, ServerIssue> {
        let tls = connection::tls_config(&policy)?;
        let limits = SharedLimits::new(&policy);
        Self::bind_with(policy, tls, limits)
    }
    fn bind_with(
        policy: HttpServerPolicy,
        tls: Option<Arc<rustls::ServerConfig>>,
        limits: SharedLimits,
    ) -> Result<Self, ServerIssue> {
        policy
            .validate()
            .map_err(|_| ServerIssue::AddressNotGranted)?;
        // Finish every bind before exposing any listener to the executor.
        let mut sockets = Vec::new();
        let mut addresses = Vec::new();
        for address in &policy.listen {
            let socket = socket2::Socket::new(
                socket2::Domain::for_address(*address),
                socket2::Type::STREAM,
                Some(socket2::Protocol::TCP),
            )
            .map_err(|_| ServerIssue::Unavailable)?;
            if address.is_ipv6() {
                socket
                    .set_only_v6(true)
                    .map_err(|_| ServerIssue::Unavailable)?;
            }
            socket
                .set_reuse_address(true)
                .map_err(|_| ServerIssue::Unavailable)?;
            socket.bind(&(*address).into()).map_err(|e| {
                if e.kind() == std::io::ErrorKind::AddrInUse {
                    ServerIssue::AddressInUse
                } else {
                    ServerIssue::AddressNotGranted
                }
            })?;
            socket
                .listen(i32::try_from(policy.limits.connections).unwrap_or(i32::MAX))
                .map_err(|_| ServerIssue::Unavailable)?;
            socket
                .set_nonblocking(true)
                .map_err(|_| ServerIssue::Unavailable)?;
            addresses.push(
                socket
                    .local_addr()
                    .ok()
                    .and_then(|a| a.as_socket())
                    .ok_or(ServerIssue::Unavailable)?,
            );
            sockets.push(std::net::TcpListener::from(socket));
        }
        let shared = Arc::new(Shared {
            bytes: limits.bytes,
            connections: limits.connections,
            requests: limits.requests,
            workers: limits.workers,
            totals: limits.totals,
            listening: std::sync::atomic::AtomicUsize::new(sockets.len()),
            policy,
            state: Mutex::new(State {
                queue: VecDeque::new(),
                stopped: false,
                receiving: 0,
                manual_waiters: 0,
                report: ServeReport::default(),
            }),
            changed: Condvar::new(),
            stop: Cancellation::default(),
            force: Cancellation::default(),
            dispatcher: AtomicBool::new(false),
        });
        let executor = Executor::start().map_err(|_| ServerIssue::Unavailable)?;
        let start = shared.clone();
        executor
            .run_task(async move {
                let listeners = sockets
                    .into_iter()
                    .map(tokio::net::TcpListener::from_std)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| ServerIssue::Unavailable)?;
                for listener in listeners {
                    tokio::spawn(connection::listen(listener, start.clone(), tls.clone()));
                }
                let stopped = start.clone();
                tokio::spawn(async move {
                    stopped.stop.cancelled().await;
                    tokio::time::sleep(stopped.policy.limits.drain).await;
                    stopped.force.cancel();
                    // Drop queued reply handles without holding the report lock.
                    let pending = std::mem::take(
                        &mut stopped
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .queue,
                    );
                    drop(pending);
                    stopped.changed.notify_all();
                });
                Ok::<_, ServerIssue>(())
            })
            .map_err(|_| ServerIssue::Unavailable)??;
        Ok(Self {
            shared,
            addresses,
            _executor: executor,
        })
    }
    pub fn is_drained(&self) -> bool {
        self.shared.stop.is_cancelled()
            && self.shared.listening.load(Ordering::Acquire) == 0
            && self.shared.connections.used() == 0
            && self.shared.requests.used() == 0
    }
    pub fn addresses(&self) -> &[SocketAddr] {
        &self.addresses
    }
    pub fn stop(&self, reason: StopReason) {
        self.shared.stop(reason);
    }
    pub fn report(&self) -> ServeReport {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .report
            .clone()
    }
    pub fn policy(&self) -> &HttpServerPolicy {
        &self.shared.policy
    }
    pub fn acquire_dispatcher(&self) -> Result<Dispatcher<'_>, ServerIssue> {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.manual_waiters != 0 || self.shared.workers.used() != 0 {
            return Err(ServerIssue::Busy);
        }
        self.shared
            .dispatcher
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| ServerIssue::Busy)?;
        Ok(Dispatcher { server: self })
    }
    pub fn accept(&self, wait: Duration) -> Result<Accepted, ServerIssue> {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if self.shared.dispatcher.load(Ordering::Acquire) {
                return Err(ServerIssue::Busy);
            }
            state.manual_waiters += 1;
        }
        let _manual = ManualWaiter(&self.shared);
        self.accept_inner(wait)
    }
    fn accept_inner(&self, wait: Duration) -> Result<Accepted, ServerIssue> {
        let deadline = Instant::now()
            .checked_add(wait)
            .ok_or(ServerIssue::UnsupportedWait)?;
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.shared.force.is_cancelled() {
                return Ok(Accepted::Stopped);
            }
            if !state.queue.is_empty() {
                let Some(worker) = self.shared.workers.reserve(1) else {
                    return Err(ServerIssue::Busy);
                };
                let mut arrived = state.queue.pop_front().expect("nonempty queue");
                arrived.reply.worker = Some(worker);
                if arrived.request.context.check().is_ok() {
                    return Ok(Accepted::Arrived(arrived));
                }
                drop(state);
                drop(arrived);
                state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
                continue;
            }
            if state.stopped && state.receiving == 0 {
                return Ok(Accepted::Stopped);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(Accepted::Idle);
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop(StopReason::Requested);
        self.shared.force.cancel();
        let pending = std::mem::take(
            &mut self
                .shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .queue,
        );
        drop(pending);
    }
}
struct ManualWaiter<'a>(&'a Shared);
impl Drop for ManualWaiter<'_> {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .manual_waiters -= 1;
    }
}
pub struct Dispatcher<'a> {
    server: &'a Server,
}
impl Dispatcher<'_> {
    pub fn accept(&self, wait: Duration) -> Result<Accepted, ServerIssue> {
        self.server.accept_inner(wait)
    }
}
impl Drop for Dispatcher<'_> {
    fn drop(&mut self) {
        self.server
            .shared
            .dispatcher
            .store(false, Ordering::Release);
    }
}

#[derive(Clone, Debug)]
struct SharedLimits {
    bytes: Budget,
    connections: Budget,
    requests: Budget,
    workers: Budget,
    totals: crate::ledger::Ledgers,
}
impl SharedLimits {
    fn new(policy: &HttpServerPolicy) -> Self {
        let limits = &policy.limits;
        Self {
            bytes: Budget::new(limits.in_flight_bytes),
            connections: Budget::new(limits.connections),
            requests: Budget::new(limits.pending_requests.saturating_add(limits.workers)),
            workers: Budget::new(limits.workers),
            totals: limits.maximum_requests.map_or_else(Default::default, |n| {
                crate::ledger::Ledgers::default()
                    .with_total(n, None)
                    .expect("root total")
            }),
        }
    }
    fn narrowed(&self, policy: &HttpServerPolicy) -> Option<Self> {
        let limits = &policy.limits;
        Some(Self {
            bytes: self.bytes.narrowed(limits.in_flight_bytes),
            connections: self.connections.narrowed(limits.connections),
            requests: self
                .requests
                .narrowed(limits.pending_requests.saturating_add(limits.workers)),
            workers: self.workers.narrowed(limits.workers),
            totals: match limits.maximum_requests {
                None => self.totals.clone(),
                Some(n) => self.totals.with_total(n, None)?,
            },
        })
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
