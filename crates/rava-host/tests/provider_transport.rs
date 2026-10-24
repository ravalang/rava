//! Local TLS tests use synthetic credentials and never connect to public services.
use rava_host::providers::{
    CredentialIssue, CredentialResolver, InitializationIssue as Init, Secret, ServiceKind,
};
use rava_host::transport::{
    Cancellation, ResolveFuture, Resolver, TransportIssue as Issue, TransportPolicy, WireRequest,
};
use rava_host::{Host, Kind, LaunchSelections, Persistence, Request};
use rava_services::{
    contracts::CommitState,
    provider::{AdapterBinding, ProviderRequest},
};
use std::{
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpListener},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

struct Credentials {
    value: Option<&'static str>,
    calls: AtomicUsize,
}
impl CredentialResolver for Credentials {
    fn resolve(&self, name: &str) -> Result<Option<Secret>, CredentialIssue> {
        assert_eq!(name, "RAVA_SYNTHETIC_PROVIDER_KEY");
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(self.value.map(|s| Secret::new(s.into())))
    }
}
fn credentials(value: Option<&'static str>) -> Arc<Credentials> {
    Arc::new(Credentials {
        value,
        calls: AtomicUsize::new(0),
    })
}
struct LocalDns {
    calls: AtomicUsize,
    ip: IpAddr,
}
impl Resolver for LocalDns {
    fn resolve(&self, host: String, port: u16, _: usize) -> ResolveFuture {
        assert!(["provider.test", "wrong.test", "localhost"].contains(&host.as_str()));
        self.calls.fetch_add(1, Ordering::Relaxed);
        let address = SocketAddr::new(self.ip, port);
        Box::pin(async move { Ok(vec![address]) })
    }
}
fn request(kind: ServiceKind, origin: &str, maximum: usize, timeout: Duration) -> Request {
    let (implementation, config) = match kind {
        ServiceKind::Speech => (
            "openai-speech",
            serde_json::json!({"model":"whisper-1","language":"auto","timestamps":true,"diarization":false}),
        ),
        ServiceKind::Text => (
            "openai-text",
            serde_json::json!({"model":"local-fixture-model","language":"pt","maximum_output_tokens":16,"summary_policy":"complete"}),
        ),
        ServiceKind::Mail => (
            "resend-mail",
            serde_json::json!({"sender":"fixture@example.test"}),
        ),
        ServiceKind::Decision => (
            "openai-decisions",
            serde_json::json!({"model":"local-fixture-model"}),
        ),
    };
    Request {
        file_policy: None,
        name: "provider".into(),
        kind: Kind::ProviderGrant,
        root: None,
        maximum,
        persistence: Persistence::Written,
        provider: Some(ProviderRequest {
            operations: vec![kind.operation().into()],
            origins: vec![origin.into()],
            credential_env: "RAVA_SYNTHETIC_PROVIDER_KEY".into(),
            maximum_bytes: maximum,
            timeout_nanoseconds: timeout.as_nanos() as u64,
            adapter: Some(AdapterBinding {
                name: "local".into(),
                implementation: implementation.into(),
                version: "1.0.0".into(),
                config: Some(config),
            }),
        }),
    }
}
fn wire() -> WireRequest {
    WireRequest {
        body: b"{\"fixture\":true}".to_vec(),
        content_type: "application/json".into(),
        idempotency_key: None,
    }
}
#[derive(Clone)]
struct Scenario {
    header: String,
    chunks: Vec<(Duration, Vec<u8>)>,
    delay: Duration,
    drop_request: bool,
}
impl Scenario {
    fn reply(status: u16, headers: &str, body: &[u8]) -> Self {
        Self {
            header: format!(
                "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
                body.len()
            ),
            chunks: vec![(Duration::ZERO, body.to_vec())],
            delay: Duration::ZERO,
            drop_request: false,
        }
    }
}
struct Server {
    port: u16,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<Vec<u8>>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    fn new(scenario: Scenario) -> Self {
        let cert =
            rustls::pki_types::CertificateDer::from(include_bytes!("tls/server.der").to_vec());
        let key =
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(
                include_bytes!("tls/server-key.der").to_vec(),
            ));
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(vec![]));
        let worker_stop = stop.clone();
        let observed = requests.clone();
        let thread = std::thread::spawn(move || {
            let mut connections = vec![];
            while !worker_stop.load(Ordering::Acquire) {
                let socket = match listener.accept() {
                    Ok((s, _)) => s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                let config = config.clone();
                let scenario = scenario.clone();
                let observed = observed.clone();
                let stop = worker_stop.clone();
                connections.push(std::thread::spawn(move || {
                    socket.set_nonblocking(false).unwrap();
                    let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
                    let _ = socket.set_write_timeout(Some(Duration::from_secs(3)));
                    let session = rustls::ServerConnection::new(config).unwrap();
                    let mut stream = rustls::StreamOwned::new(session, socket);
                    let mut bytes = vec![];
                    let mut chunk = [0u8; 4096];
                    loop {
                        let n = match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        bytes.extend_from_slice(&chunk[..n]);
                        if bytes.len() > 131072 {
                            return;
                        }
                        if let Some(end) = bytes.windows(4).position(|s| s == b"\r\n\r\n") {
                            let header =
                                String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
                            let length = header
                                .lines()
                                .find_map(|l| {
                                    l.strip_prefix("content-length:")
                                        .and_then(|s| s.trim().parse::<usize>().ok())
                                })
                                .unwrap_or(0);
                            if bytes.len() >= end + 4 + length {
                                break;
                            }
                        }
                    }
                    observed.lock().unwrap().push(bytes);
                    if scenario.drop_request {
                        return;
                    }
                    let delay = |duration: Duration| {
                        let until = Instant::now() + duration;
                        while Instant::now() < until {
                            if stop.load(Ordering::Acquire) {
                                return false;
                            }
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        true
                    };
                    if !delay(scenario.delay) {
                        return;
                    }
                    if stream
                        .write_all(scenario.header.as_bytes())
                        .and_then(|_| stream.flush())
                        .is_err()
                    {
                        return;
                    }
                    for (pause, bytes) in scenario.chunks {
                        if !delay(pause) {
                            return;
                        }
                        if stream
                            .write_all(&bytes)
                            .and_then(|_| stream.flush())
                            .is_err()
                        {
                            return;
                        }
                    }
                    stream.conn.send_close_notify();
                    let _ = stream.flush();
                }));
            }
            for thread in connections {
                thread.join().unwrap();
            }
        });
        Self {
            port,
            stop,
            requests,
            thread: Some(thread),
        }
    }
    fn origin(&self) -> String {
        format!("https://provider.test:{}", self.port)
    }
    fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
    fn wait_for_request(&self) {
        let until = Instant::now() + Duration::from_secs(5);
        while self.count() == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(self.count(), 1);
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}
fn setup(
    server: &Server,
    kind: ServiceKind,
    limit: usize,
    timeout: Duration,
) -> (Host, rava_host::Grant, Arc<LocalDns>) {
    let mut host = Host::memory();
    host.set_credential_resolver(credentials(Some("synthetic-private-token")))
        .unwrap();
    let dns = Arc::new(LocalDns {
        calls: AtomicUsize::new(0),
        ip: "127.0.0.1".parse().unwrap(),
    });
    let policy = TransportPolicy {
        private_addresses: ["127.0.0.1".parse().unwrap()].into(),
        additional_roots: vec![include_bytes!("tls/ca.pem").to_vec()],
        resolver: dns.clone(),
        ..TransportPolicy::default()
    };
    host.set_transport_policy(policy).unwrap();
    let grant = host
        .grant(request(kind, &server.origin(), limit, timeout))
        .unwrap();
    (host, grant, dns)
}
#[test]
fn local_initialization_credentials_reuse_and_kind_checks() {
    for kind in [ServiceKind::Speech, ServiceKind::Text, ServiceKind::Mail] {
        let mut host = Host::memory();
        let c = credentials(Some("synthetic-secret"));
        host.set_credential_resolver(c.clone()).unwrap();
        let r = request(
            kind,
            "https://example.invalid",
            1024,
            Duration::from_secs(1),
        );
        let grant = host.grant(r.clone()).unwrap();
        assert_eq!(host.grant(r).unwrap(), grant);
        assert_eq!(c.calls.load(Ordering::Relaxed), 1);
        let provider = host.configure_provider(grant, kind).unwrap();
        assert_eq!(provider.kind(), kind);
        assert!(!format!("{host:?} {provider:?}").contains("synthetic-secret"));
        let wrong = if kind == ServiceKind::Text {
            ServiceKind::Mail
        } else {
            ServiceKind::Text
        };
        assert_eq!(
            host.configure_provider(grant, wrong).unwrap_err(),
            Init::UnsupportedFeature
        );
        assert!(host.set_credential_resolver(credentials(None)).is_err());
        assert!(
            host.set_transport_policy(TransportPolicy::default())
                .is_err()
        );
        let foreign = Host::memory();
        assert_eq!(foreign.validate_provider(provider), Err(Init::Denied));
        host.revoke(grant).unwrap();
        assert_eq!(host.validate_provider(provider), Err(Init::Denied));
    }
}
#[test]
fn initialization_issues_do_not_start_network() {
    for (value, expected) in [
        (None, Init::MissingCredential),
        (Some(""), Init::MissingCredential),
        (Some("bad\r\nheader"), Init::InvalidConfiguration),
        (Some("é"), Init::InvalidConfiguration),
    ] {
        let mut host = Host::memory();
        host.set_credential_resolver(credentials(value)).unwrap();
        let g = host
            .grant(request(
                ServiceKind::Text,
                "https://example.invalid",
                1024,
                Duration::from_secs(1),
            ))
            .unwrap();
        assert_eq!(
            host.configure_provider(g, ServiceKind::Text).unwrap_err(),
            expected
        );
        assert_eq!(host.active_provider_requests(), 0);
    }
    for (implementation, version, expected) in [
        ("uninstalled", "1.0.0", Init::AdapterUnavailable),
        ("openai-text", "99.0.0", Init::IncompatibleVersion),
    ] {
        let mut host = Host::memory();
        let c = credentials(Some("synthetic-secret"));
        host.set_credential_resolver(c.clone()).unwrap();
        let mut r = request(
            ServiceKind::Text,
            "https://example.invalid",
            1024,
            Duration::from_secs(1),
        );
        let b = r.provider.as_mut().unwrap().adapter.as_mut().unwrap();
        b.implementation = implementation.into();
        b.version = version.into();
        b.config = None;
        let g = host.grant(r).unwrap();
        assert_eq!(
            host.configure_provider(g, ServiceKind::Text).unwrap_err(),
            expected
        );
        assert_eq!(c.calls.load(Ordering::Relaxed), 0);
    }
}
#[test]
fn https_headers_body_routes_and_dns_pin() {
    for kind in [ServiceKind::Speech, ServiceKind::Text, ServiceKind::Mail] {
        let server = Server::new(Scenario::reply(
            200,
            "Content-Type: application/json\r\nX-Request-Id: fixture-1\r\n",
            b"{}",
        ));
        let (host, g, dns) = setup(&server, kind, 4096, Duration::from_secs(5));
        let p = host.configure_provider(g, kind).unwrap();
        let result = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap();
        assert_eq!(result.status, 200);
        assert_eq!(result.body, b"{}");
        assert_eq!(result.headers["x-request-id"], ["fixture-1"]);
        assert_eq!(dns.calls.load(Ordering::Relaxed), 1);
        assert_eq!(server.count(), 1);
        let requests = server.requests.lock().unwrap();
        let text = String::from_utf8_lossy(&requests[0]);
        assert!(text.starts_with(&format!("POST {} HTTP/1.1", kind.route())));
        assert!(
            text.to_ascii_lowercase()
                .contains("authorization: bearer synthetic-private-token")
        );
        assert!(text.ends_with("{\"fixture\":true}"));
        assert!(!format!("{result:?}").contains("fixture-1"));
        assert_eq!(host.active_provider_requests(), 0);
    }
}
#[test]
fn server_status_is_preserved_without_retry() {
    for status in [204, 400, 401, 403, 429, 500, 503] {
        let server = Server::new(Scenario::reply(status, "Retry-After: 3\r\n", b""));
        let (host, g, _) = setup(&server, ServiceKind::Text, 1024, Duration::from_secs(5));
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let r = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap();
        assert_eq!(r.status, status);
        assert_eq!(r.headers["retry-after"], ["3"]);
        assert_eq!(server.count(), 1);
    }
}
#[test]
fn redirects_and_compression_return_typed_failure() {
    for (status, header, issue) in [
        (
            302,
            "Location: https://other.invalid/\r\n",
            Issue::Redirected,
        ),
        (
            200,
            "Content-Encoding: gzip\r\n",
            Issue::UnsupportedEncoding,
        ),
    ] {
        let server = Server::new(Scenario::reply(status, header, b"data"));
        let (host, g, _) = setup(&server, ServiceKind::Text, 1024, Duration::from_secs(5));
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let e = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap_err();
        assert_eq!(e.issue, issue);
        assert_eq!(e.commitment, CommitState::Unknown);
        assert_eq!(e.partial.unwrap().status, status);
        assert_eq!(server.count(), 1);
    }
}
#[test]
fn body_length_and_streaming_limits_preserve_bounded_prefix() {
    for chunks in [false, true] {
        let mut scenario = Scenario::reply(200, "", &[b'x'; 129]);
        if chunks {
            scenario.header =
                "HTTP/1.1 200 Fixture\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
                    .into();
            scenario.chunks = vec![(
                Duration::ZERO,
                [b"81\r\n".as_slice(), &[b'x'; 129], b"\r\n0\r\n\r\n"].concat(),
            )];
        }
        let server = Server::new(scenario);
        let (host, g, _) = setup(&server, ServiceKind::Text, 128, Duration::from_secs(5));
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let e = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap_err();
        assert_eq!(e.issue, Issue::ResponseTooLarge);
        assert_eq!(e.partial.unwrap().body.len(), if chunks { 128 } else { 0 });
        assert_eq!(host.active_provider_requests(), 0);
    }
}
#[test]
fn truncated_and_dropped_responses_preserve_uncertain_submission() {
    for drop_request in [false, true] {
        let mut scenario = Scenario::reply(200, "", b"abc");
        scenario.header = scenario
            .header
            .replace("Content-Length: 3", "Content-Length: 10");
        scenario.drop_request = drop_request;
        let server = Server::new(scenario);
        let (host, g, _) = setup(&server, ServiceKind::Text, 1024, Duration::from_secs(5));
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let e = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap_err();
        assert_eq!(e.issue, Issue::InvalidResponse);
        assert_eq!(e.commitment, CommitState::Unknown);
        if !drop_request {
            assert_eq!(e.partial.unwrap().body, b"abc");
        }
        assert_eq!(server.count(), 1);
    }
}
#[test]
fn deadlines_cover_response_headers_and_body() {
    for after_headers in [false, true] {
        let mut scenario = Scenario::reply(200, "", b"abcdef");
        if after_headers {
            scenario.chunks = vec![
                (Duration::ZERO, b"abc".to_vec()),
                (Duration::from_secs(2), b"def".to_vec()),
            ];
        } else {
            scenario.delay = Duration::from_secs(2);
        }
        let server = Server::new(scenario);
        let (host, g, _) = setup(&server, ServiceKind::Text, 1024, Duration::from_millis(500));
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let start = Instant::now();
        let e = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap_err();
        assert_eq!(e.issue, Issue::DeadlineExceeded);
        assert_eq!(e.commitment, CommitState::Unknown);
        assert!(start.elapsed() < Duration::from_secs(2));
        if after_headers {
            assert_eq!(e.partial.unwrap().body, b"abc");
        }
        assert_eq!(host.active_provider_requests(), 0);
    }
}
#[test]
fn cancellation_and_revocation_stop_active_request() {
    for revoke in [false, true] {
        let mut scenario = Scenario::reply(200, "", b"ok");
        scenario.delay = Duration::from_secs(2);
        let server = Server::new(scenario);
        let (host, g, _) = setup(&server, ServiceKind::Text, 1024, Duration::from_secs(5));
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let revoker = host.provider_revoker(g).unwrap();
        let cancel = Cancellation::default();
        std::thread::scope(|s| {
            let c = cancel.clone();
            let handle = s.spawn(|| host.dispatch_provider(p, wire(), c));
            server.wait_for_request();
            if revoke {
                revoker.revoke();
            } else {
                cancel.cancel();
                cancel.cancel();
            }
            let e = handle.join().unwrap().unwrap_err();
            assert_eq!(
                e.issue,
                if revoke {
                    Issue::Revoked
                } else {
                    Issue::Cancelled
                }
            );
            assert_eq!(e.commitment, CommitState::Unknown);
        });
        assert_eq!(host.active_provider_requests(), 0);
    }
}
#[test]
fn cancelled_request_and_input_limits_never_connect() {
    let server = Server::new(Scenario::reply(200, "", b""));
    let (host, g, _) = setup(&server, ServiceKind::Text, 16, Duration::from_secs(5));
    let p = host.configure_provider(g, ServiceKind::Text).unwrap();
    let c = Cancellation::default();
    c.cancel();
    let e = host.dispatch_provider(p, wire(), c).unwrap_err();
    assert_eq!(e.issue, Issue::Cancelled);
    assert_eq!(e.commitment, CommitState::NotSubmitted);
    let mut r = wire();
    r.body = vec![0; 17];
    assert_eq!(
        host.dispatch_provider(p, r, Cancellation::default())
            .unwrap_err()
            .issue,
        Issue::RequestTooLarge
    );
    let mut r = wire();
    r.content_type = "json\r\nAuthorization: injected".into();
    assert_eq!(
        host.dispatch_provider(p, r, Cancellation::default())
            .unwrap_err()
            .issue,
        Issue::InvalidRequest
    );
    let mut r = wire();
    r.idempotency_key = Some("text-key".into());
    assert_eq!(
        host.dispatch_provider(p, r, Cancellation::default())
            .unwrap_err()
            .issue,
        Issue::InvalidRequest
    );
    assert_eq!(server.count(), 0);
}
#[test]
fn default_policy_and_tls_identity_are_enforced() {
    for mode in [0, 1, 2] {
        let server = Server::new(Scenario::reply(200, "", b""));
        let mut host = Host::memory();
        host.set_credential_resolver(credentials(Some("synthetic-private-token")))
            .unwrap();
        let mut policy = TransportPolicy {
            resolver: Arc::new(LocalDns {
                calls: AtomicUsize::new(0),
                ip: "127.0.0.1".parse().unwrap(),
            }),
            ..TransportPolicy::default()
        };
        if mode > 0 {
            policy
                .private_addresses
                .insert("127.0.0.1".parse().unwrap());
        }
        if mode == 2 {
            policy
                .additional_roots
                .push(include_bytes!("tls/ca.pem").to_vec());
        }
        host.set_transport_policy(policy).unwrap();
        let origin = if mode == 2 {
            server.origin().replace("provider.test", "wrong.test")
        } else {
            server.origin()
        };
        let g = host
            .grant(request(
                ServiceKind::Text,
                &origin,
                1024,
                Duration::from_secs(5),
            ))
            .unwrap();
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let e = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap_err();
        assert_eq!(
            e.issue,
            if mode == 0 {
                Issue::Denied
            } else {
                Issue::Unavailable
            }
        );
        assert_eq!(e.commitment, CommitState::NotSubmitted);
        assert_eq!(server.count(), 0);
        assert!(!format!("{e:?}").contains("synthetic-private-token"));
    }
}
#[test]
fn private_and_special_ip_ranges_are_rejected() {
    for ip in [
        "0.0.0.0",
        "10.0.0.1",
        "100.64.0.1",
        "127.0.0.1",
        "169.254.169.254",
        "172.16.0.1",
        "192.168.1.1",
        "192.0.2.1",
        "198.18.0.1",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:127.0.0.1",
        "fc00::1",
        "fe80::1",
        "ff02::1",
        "2001:db8::1",
        "2002::1",
        "3fff::1",
    ] {
        assert!(
            !rava_host::transport::public_address(ip.parse().unwrap()),
            "{ip}"
        );
    }
    for ip in [
        "8.8.8.8",
        "1.1.1.1",
        "2606:4700:4700::1111",
        "2001:4860:4860::8888",
    ] {
        assert!(
            rava_host::transport::public_address(ip.parse().unwrap()),
            "{ip}"
        );
    }
}

#[test]
fn header_budget_and_large_credentials_are_checked() {
    let server = Server::new(Scenario::reply(
        200,
        &format!("X-Large: {}\r\n", "x".repeat(2048)),
        b"",
    ));
    let mut host = Host::memory();
    host.set_credential_resolver(credentials(Some("synthetic-private-token")))
        .unwrap();
    let policy = TransportPolicy {
        maximum_header_bytes: 1024,
        private_addresses: ["127.0.0.1".parse().unwrap()].into(),
        additional_roots: vec![include_bytes!("tls/ca.pem").to_vec()],
        resolver: Arc::new(LocalDns {
            calls: AtomicUsize::new(0),
            ip: "127.0.0.1".parse().unwrap(),
        }),
        ..TransportPolicy::default()
    };
    host.set_transport_policy(policy).unwrap();
    let g = host
        .grant(request(
            ServiceKind::Text,
            &server.origin(),
            1024,
            Duration::from_secs(5),
        ))
        .unwrap();
    let p = host.configure_provider(g, ServiceKind::Text).unwrap();
    let e = host
        .dispatch_provider(p, wire(), Cancellation::default())
        .unwrap_err();
    assert_eq!(e.issue, Issue::HeaderTooLarge);
    assert_eq!(e.partial.unwrap().body.len(), 0);
    assert_eq!(server.count(), 1);
    let mut host = Host::memory();
    host.set_transport_policy(TransportPolicy {
        maximum_credential_bytes: 4,
        ..TransportPolicy::default()
    })
    .unwrap();
    host.set_credential_resolver(credentials(Some("too-long")))
        .unwrap();
    let g = host
        .grant(request(
            ServiceKind::Text,
            "https://example.invalid",
            1024,
            Duration::from_secs(1),
        ))
        .unwrap();
    assert_eq!(
        host.configure_provider(g, ServiceKind::Text).unwrap_err(),
        Init::InvalidConfiguration
    );
}
struct DelayedDns {
    began: Arc<AtomicBool>,
}
impl Resolver for DelayedDns {
    fn resolve(&self, _: String, _: u16, _: usize) -> ResolveFuture {
        self.began.store(true, Ordering::Release);
        Box::pin(async {
            std::future::pending::<()>().await;
            Err(())
        })
    }
}
#[test]
fn cancellation_deadline_and_admission_during_dns() {
    for cancelled in [false, true] {
        let mut host = Host::memory();
        let began = Arc::new(AtomicBool::new(false));
        host.set_credential_resolver(credentials(Some("synthetic-private-token")))
            .unwrap();
        host.set_transport_policy(TransportPolicy {
            maximum_concurrent_requests: 1,
            resolver: Arc::new(DelayedDns {
                began: began.clone(),
            }),
            ..TransportPolicy::default()
        })
        .unwrap();
        let g = host
            .grant(request(
                ServiceKind::Text,
                "https://example.invalid",
                1024,
                Duration::from_millis(300),
            ))
            .unwrap();
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let cancellation = Cancellation::default();
        std::thread::scope(|s| {
            let c = cancellation.clone();
            let first = s.spawn(|| host.dispatch_provider(p, wire(), c));
            let deadline = Instant::now() + Duration::from_secs(2);
            while !began.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(began.load(Ordering::Acquire));
            assert_eq!(
                host.dispatch_provider(p, wire(), Cancellation::default())
                    .unwrap_err()
                    .issue,
                Issue::Busy
            );
            if cancelled {
                cancellation.cancel();
            }
            let e = first.join().unwrap().unwrap_err();
            assert_eq!(
                e.issue,
                if cancelled {
                    Issue::Cancelled
                } else {
                    Issue::DeadlineExceeded
                }
            );
            assert_eq!(e.commitment, CommitState::NotSubmitted);
        });
        assert_eq!(host.active_provider_requests(), 0);
    }
}
struct ManyDns(Vec<IpAddr>);
impl Resolver for ManyDns {
    fn resolve(&self, _: String, port: u16, _: usize) -> ResolveFuture {
        let addresses = self
            .0
            .iter()
            .map(|a| SocketAddr::new(*a, port))
            .collect::<Vec<_>>();
        Box::pin(async move { Ok(addresses) })
    }
}
#[test]
fn all_resolved_addresses_and_the_result_count_are_checked() {
    for addresses in [
        vec![],
        vec!["127.0.0.1", "169.254.169.254"],
        vec!["127.0.0.1"; 3],
    ] {
        let server = Server::new(Scenario::reply(200, "", b""));
        let mut host = Host::memory();
        host.set_credential_resolver(credentials(Some("synthetic-private-token")))
            .unwrap();
        host.set_transport_policy(TransportPolicy {
            maximum_addresses: 2,
            private_addresses: ["127.0.0.1".parse().unwrap()].into(),
            additional_roots: vec![include_bytes!("tls/ca.pem").to_vec()],
            resolver: Arc::new(ManyDns(
                addresses.into_iter().map(|a| a.parse().unwrap()).collect(),
            )),
            ..TransportPolicy::default()
        })
        .unwrap();
        let g = host
            .grant(request(
                ServiceKind::Text,
                &server.origin(),
                1024,
                Duration::from_secs(2),
            ))
            .unwrap();
        let p = host.configure_provider(g, ServiceKind::Text).unwrap();
        let e = host
            .dispatch_provider(p, wire(), Cancellation::default())
            .unwrap_err();
        assert_eq!(e.issue, Issue::Denied);
        assert_eq!(e.commitment, CommitState::NotSubmitted);
        assert_eq!(server.count(), 0);
    }
}
#[test]
fn revocation_and_reinstallation_keep_old_handles_revoked() {
    let mut host = Host::memory();
    let c = credentials(Some("synthetic-private-token"));
    host.set_credential_resolver(c.clone()).unwrap();
    let request = request(
        ServiceKind::Text,
        "https://example.invalid",
        1024,
        Duration::from_secs(1),
    );
    let g = host.grant(request.clone()).unwrap();
    let old = host.configure_provider(g, ServiceKind::Text).unwrap();
    host.provider_revoker(g).unwrap().revoke();
    let new = host.grant(request).unwrap();
    assert_ne!(new, g);
    assert_eq!(host.validate_provider(old), Err(Init::Denied));
    assert!(host.configure_provider(new, ServiceKind::Text).is_ok());
    assert_eq!(c.calls.load(Ordering::Relaxed), 2);
}
#[test]
fn independent_secrets_and_primary_origin_remain_scoped() {
    let server = Server::new(Scenario::reply(200, "", b"{}"));
    for token in ["one-fixture-token", "two-fixture-token"] {
        let mut host = Host::memory();
        host.set_credential_resolver(credentials(Some(token)))
            .unwrap();
        host.set_transport_policy(TransportPolicy {
            private_addresses: ["127.0.0.1".parse().unwrap()].into(),
            additional_roots: vec![include_bytes!("tls/ca.pem").to_vec()],
            resolver: Arc::new(LocalDns {
                calls: AtomicUsize::new(0),
                ip: "127.0.0.1".parse().unwrap(),
            }),
            ..TransportPolicy::default()
        })
        .unwrap();
        let mut r = request(
            ServiceKind::Mail,
            &server.origin(),
            1024,
            Duration::from_secs(5),
        );
        r.provider
            .as_mut()
            .unwrap()
            .origins
            .push("https://unused.invalid".into());
        let g = host.grant(r).unwrap();
        let p = host.configure_provider(g, ServiceKind::Mail).unwrap();
        let mut w = wire();
        w.idempotency_key = Some("fixture-delivery-key".into());
        host.dispatch_provider(p, w, Cancellation::default())
            .unwrap();
        let all = server.requests.lock().unwrap();
        let content = String::from_utf8_lossy(all.last().unwrap()).to_ascii_lowercase();
        assert!(content.contains(&format!("authorization: bearer {token}")));
        assert!(content.contains("idempotency-key: fixture-delivery-key"));
    }
    assert_eq!(server.count(), 2);
}

#[test]
fn identity_content_coding_is_case_insensitive() {
    for encoding in ["identity", "Identity", "IDENTITY", "iDeNtItY"] {
        let server = Server::new(Scenario::reply(
            200,
            &format!("Content-Encoding: {encoding}\r\n"),
            b"{}",
        ));
        let (host, g, _) = setup(&server, ServiceKind::Text, 1024, Duration::from_secs(5));
        let provider = host.configure_provider(g, ServiceKind::Text).unwrap();
        let result = host
            .dispatch_provider(provider, wire(), Cancellation::default())
            .unwrap();
        assert_eq!(result.body, b"{}");
        assert_eq!(server.count(), 1);
    }
}
#[test]
fn provider_calls_are_spent_at_dispatch() {
    let server = Server::new(Scenario::reply(
        200,
        "Content-Type: application/json\r\n",
        b"{}",
    ));
    let (mut host, _, _) = setup(&server, ServiceKind::Text, 1024, Duration::from_secs(5));
    let mut selections = LaunchSelections::from(vec![Request {
        name: "counted".into(),
        ..request(
            ServiceKind::Text,
            &server.origin(),
            1024,
            Duration::from_secs(5),
        )
    }]);
    selections.provider_calls.insert("counted".into(), 1);
    let g = host.install_selections(selections).unwrap()[0];
    let p = host.configure_provider(g, ServiceKind::Text).unwrap();
    // A call refused before dispatch spends nothing.
    let mut large = wire();
    large.body = vec![b'x'; 2048];
    let refused = host
        .dispatch_provider(p, large, Cancellation::default())
        .unwrap_err();
    assert_eq!(refused.issue, Issue::RequestTooLarge);
    let sent = host
        .dispatch_provider(p, wire(), Cancellation::default())
        .unwrap();
    assert_eq!(sent.status, 200);
    let spent = host
        .dispatch_provider(p, wire(), Cancellation::default())
        .unwrap_err();
    assert_eq!(spent.issue, Issue::Denied);
    assert_eq!(server.count(), 1, "the refused call never connects");
}
