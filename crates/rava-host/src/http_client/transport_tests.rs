use super::*;
use crate::{
    http_policy::{AddressClass, HttpProxy},
    http_server::{Accepted, Request as Incoming, Response, Server, StopReason},
    http_server_policy::HttpServerPolicy,
};
use rustls::pki_types::pem::PemObject;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::atomic::AtomicU64,
};

struct Fixture {
    server: Arc<Server>,
    worker: Option<std::thread::JoinHandle<()>>,
    peers: Arc<Mutex<Vec<SocketAddr>>>,
}
impl Fixture {
    fn new(answer: impl Fn(Incoming) -> Response + Send + 'static) -> Self {
        Self::with_policy(
            HttpServerPolicy::loopback("127.0.0.1:0".parse().unwrap()).unwrap(),
            answer,
        )
    }
    fn with_policy(
        policy: HttpServerPolicy,
        answer: impl Fn(Incoming) -> Response + Send + 'static,
    ) -> Self {
        let server = Arc::new(Server::bind(policy).unwrap());
        let serving = server.clone();
        let peers = Arc::new(Mutex::new(Vec::new()));
        let recorded = peers.clone();
        let worker = std::thread::spawn(move || {
            loop {
                match serving.accept(Duration::from_millis(20)).unwrap() {
                    Accepted::Arrived(arrived) => {
                        recorded.lock().unwrap().push(arrived.request.peer);
                        let _ = arrived.reply.respond(answer(arrived.request));
                    }
                    Accepted::Idle => {}
                    Accepted::Stopped => break,
                }
            }
        });
        Self {
            server,
            worker: Some(worker),
            peers,
        }
    }
    fn port(&self) -> u16 {
        self.server.addresses()[0].port()
    }
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.stop(StopReason::Requested);
        if let Some(worker) = self.worker.take() {
            worker.join().unwrap();
        }
    }
}
fn response(status: u16, body: &[u8], headers: &[(&str, &str)]) -> Response {
    Response {
        status,
        body: body.to_vec(),
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).into(), v.as_bytes().to_vec()))
            .collect(),
        compress: false,
    }
}
fn request(url: String) -> HttpRequest {
    HttpRequest {
        method: Method::Get,
        url,
        headers: Vec::new(),
        body: Vec::new(),
    }
}
fn policy(port: u16) -> HttpPolicy {
    let mut p = HttpPolicy::site(Origin::parse(&format!("http://127.0.0.1:{port}")).unwrap());
    p.address_classes = vec![AddressClass::Loopback];
    p
}
fn send(host: &Host, grant: Grant, request: HttpRequest) -> Result<HttpResponse, HttpFailure> {
    host.http_send(
        grant,
        request,
        Instant::now() + Duration::from_secs(5),
        Cancellation::default(),
    )
}
#[allow(clippy::result_large_err)] // Mirrors the host API: both branches retain progress.
fn exchange(
    host: &Host,
    grant: Grant,
    request: HttpRequest,
    options: exchange::ExchangeOptions,
) -> Result<exchange::Exchange, exchange::ExchangeFailure> {
    host.http_exchange(
        grant,
        request,
        options,
        Instant::now() + Duration::from_secs(5),
        Cancellation::default(),
    )
}

#[test]
fn a_connection_is_reused_only_after_fresh_address_validation() {
    struct Resolver {
        calls: AtomicU64,
    }
    impl crate::transport::Resolver for Resolver {
        fn resolve(&self, _: String, port: u16, _: usize) -> crate::transport::ResolveFuture {
            let call = self.calls.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move {
                Ok(vec![SocketAddr::new(
                    if call < 2 { "127.0.0.1" } else { "10.1.1.1" }
                        .parse()
                        .unwrap(),
                    port,
                )])
            })
        }
    }
    let fixture = Fixture::new(|_| response(200, b"pooled", &[]));
    let mut host = Host::real_for_tests();
    let mut p = policy(fixture.port());
    p.origins = Origins::Listed(vec![
        Origin::parse(&format!("http://pool.test:{}", fixture.port())).unwrap(),
    ]);
    let resolver = Arc::new(Resolver {
        calls: AtomicU64::new(0),
    });
    assert!(host.http.resolver.set(resolver.clone()).is_ok());
    let grant = host.http_grant("pool", p).unwrap();
    let url = format!("http://pool.test:{}/", fixture.port());
    for _ in 0..2 {
        assert_eq!(
            send(&host, grant, request(url.clone())).unwrap().body,
            b"pooled"
        );
    }
    let peers = fixture.peers.lock().unwrap();
    assert_eq!(peers.len(), 2);
    assert_eq!(peers[0], peers[1]);
    drop(peers);
    assert_eq!(
        send(&host, grant, request(url)).unwrap_err().issue,
        HttpIssue::AddressRefused
    );
    assert_eq!(resolver.calls.load(Ordering::Relaxed), 3);
}

#[test]
fn decoding_preserves_wire_metadata_and_honors_raw_and_expansion_bounds() {
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(&vec![b'x'; 8192]).unwrap();
    let compressed = gzip.finish().unwrap();
    let raw = compressed.clone();
    let fixture =
        Fixture::new(move |_| response(200, &compressed, &[("content-encoding", "gzip")]));
    let mut host = Host::real_for_tests();
    let grant = host.http_grant("decode", policy(fixture.port())).unwrap();
    let result = exchange(
        &host,
        grant,
        request(fixture.url("/")),
        exchange::ExchangeOptions::default(),
    )
    .unwrap();
    assert!(result.wire.decoded);
    assert_eq!(result.wire.encoded_bytes, raw.len() as u64);
    assert_eq!(result.wire.content_length, Some(raw.len() as u64));
    let response = result.response.unwrap();
    assert_eq!(response.body, vec![b'x'; 8192]);
    assert!(
        !response
            .headers
            .iter()
            .any(|(n, _)| n == "content-length" || n == "content-encoding")
    );
    let options = exchange::ExchangeOptions {
        decompress: false,
        ..Default::default()
    };
    assert_eq!(
        exchange(&host, grant, request(fixture.url("/")), options)
            .unwrap()
            .response
            .unwrap()
            .body,
        raw
    );
    let mut bounded = policy(fixture.port());
    bounded.limits.buffered_response = Some(1024);
    let small = host.http_grant("small", bounded).unwrap();
    assert_eq!(
        send(&host, small, request(fixture.url("/")))
            .unwrap_err()
            .issue,
        HttpIssue::ResponseTooLarge
    );
}

#[test]
fn invalid_and_truncated_encodings_fail_without_implicit_retry() {
    let fixture = Fixture::new(|r| {
        if r.path == "/unknown" {
            response(200, b"bytes", &[("content-encoding", "br")])
        } else {
            response(200, b"\x1f\x8b\x08", &[("content-encoding", "gzip")])
        }
    });
    let mut host = Host::real_for_tests();
    let grant = host.http_grant("bad", policy(fixture.port())).unwrap();
    assert_eq!(
        send(&host, grant, request(fixture.url("/unknown")))
            .unwrap_err()
            .issue,
        HttpIssue::UnsupportedEncoding
    );
    assert_eq!(
        send(&host, grant, request(fixture.url("/truncated")))
            .unwrap_err()
            .issue,
        HttpIssue::InvalidResponse
    );
    assert_eq!(fixture.peers.lock().unwrap().len(), 2);
}

#[test]
fn redirects_cookies_and_method_changes_retain_explicit_progress() {
    let fixture = Fixture::new(|r| match r.path.as_str() {
        "/start" => response(
            302,
            b"redirect",
            &[
                ("location", "/final"),
                ("set-cookie", "session=one; Path=/; HttpOnly"),
            ],
        ),
        "/loop" => response(307, b"", &[("location", "/loop")]),
        "/missing" => response(301, b"", &[]),
        _ => {
            assert_eq!(r.method, Method::Get);
            assert!(r.body.is_empty());
            assert!(
                r.headers
                    .iter()
                    .any(|(n, v)| n == "cookie" && v == b"session=one")
            );
            response(200, b"done", &[])
        }
    });
    let mut host = Host::real_for_tests();
    let mut p = policy(fixture.port());
    p.methods.push(Method::Post);
    p.actions.send_body = true;
    let grant = host.http_grant("redirect", p).unwrap();
    let options = exchange::ExchangeOptions {
        follow_redirects: true,
        cookies: Some(cookies::CookieJar::new(Default::default()).unwrap()),
        ..Default::default()
    };
    let mut first = request(fixture.url("/start"));
    first.method = Method::Post;
    first.body = b"application mutation".to_vec();
    let result = exchange(&host, grant, first, options.clone()).unwrap();
    assert_eq!(result.hops.len(), 1);
    assert_eq!(result.response.unwrap().body, b"done");
    let failure =
        exchange(&host, grant, request(fixture.url("/loop")), options.clone()).unwrap_err();
    assert_eq!(failure.issue, exchange::ExchangeIssue::RedirectLoop);
    assert_eq!(failure.progress.hops.len(), 1);
    assert_eq!(failure.progress.response.unwrap().status, 307);
    assert_eq!(
        exchange(&host, grant, request(fixture.url("/missing")), options)
            .unwrap_err()
            .issue,
        exchange::ExchangeIssue::MissingLocation
    );
}

#[test]
fn cross_origin_redirects_strip_credentials_and_obey_origin_scope() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = seen.clone();
    let target = Fixture::new(move |r| {
        *recorded.lock().unwrap() = r.headers;
        response(200, b"target", &[])
    });
    let destination = target.url("/target");
    let redirect = destination.clone();
    let source = Fixture::new(move |_| response(307, b"", &[("location", &redirect)]));
    let mut host = Host::real_for_tests();
    let mut p = policy(source.port());
    if let Origins::Listed(origins) = &mut p.origins {
        origins.push(Origin::parse(&target.url("")).unwrap());
    }
    p.ports = Some(vec![source.port(), target.port()]);
    let grant = host.http_grant("both", p).unwrap();
    let options = exchange::ExchangeOptions {
        follow_redirects: true,
        cross_origin_headers: vec!["x-allowed".into()],
        ..Default::default()
    };
    let mut first = request(source.url("/"));
    first.headers = vec![
        ("authorization".into(), b"Bearer caller".to_vec()),
        ("cookie".into(), b"x=1".to_vec()),
        ("x-secret".into(), b"private".to_vec()),
        ("x-allowed".into(), b"yes".to_vec()),
    ];
    assert_eq!(
        exchange(&host, grant, first, options.clone())
            .unwrap()
            .response
            .unwrap()
            .body,
        b"target"
    );
    let headers = seen.lock().unwrap();
    assert!(
        !headers
            .iter()
            .any(|(n, _)| matches!(n.as_str(), "authorization" | "cookie" | "x-secret"))
    );
    assert!(headers.iter().any(|(n, _)| n == "x-allowed"));
    drop(headers);
    let restricted = host
        .http_grant("source-only", policy(source.port()))
        .unwrap();
    let failure = exchange(&host, restricted, request(source.url("/")), options).unwrap_err();
    assert_eq!(
        failure.issue,
        exchange::ExchangeIssue::Transport(HttpIssue::OriginNotGranted)
    );
    assert_eq!(failure.progress.hops.len(), 1);
}

fn head(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut byte = [0];
    while !bytes.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        bytes.push(byte[0]);
        assert!(bytes.len() < 65536);
    }
    String::from_utf8(bytes).unwrap()
}

#[test]
fn proxy_uses_ip_connect_and_keeps_its_credential_out_of_the_origin_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let connect = head(&mut stream);
        assert!(
            connect.starts_with("CONNECT 127.0.0.1:43210 HTTP/1.1"),
            "{connect}"
        );
        assert!(
            connect.to_ascii_lowercase().contains(
                "proxy-authorization: Basic proxy-secret"
                    .to_ascii_lowercase()
                    .as_str()
            )
        );
        stream
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .unwrap();
        let origin = head(&mut stream);
        assert!(origin.starts_with("GET / HTTP/1.1"));
        assert!(!origin.to_ascii_lowercase().contains("proxy-secret"));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .unwrap();
    });
    let mut p = policy(43210);
    p.transport.proxy = Some(HttpProxy {
        origin: Origin::parse(&format!("http://{proxy}")).unwrap(),
        address_classes: vec![AddressClass::Loopback],
        address_cidrs: Vec::new(),
        credential_env: Some("HTTP_PROXY_TEST_SECRET".into()),
    });
    let mut host = Host::real_for_tests();
    let grant = host
        .http_grant_with("proxy", p, |_| Some("Basic proxy-secret".into()))
        .unwrap();
    assert_eq!(
        send(&host, grant, request("http://127.0.0.1:43210/".into()))
            .unwrap()
            .body,
        b"ok"
    );
    worker.join().unwrap();
}

#[test]
fn proxy_refusal_is_explicit_and_a_revoked_pool_cannot_send() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        head(&mut stream);
        stream
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
    });
    let mut p = policy(43211);
    p.transport.proxy = Some(HttpProxy {
        origin: Origin::parse(&format!("http://{proxy}")).unwrap(),
        address_classes: vec![AddressClass::Loopback],
        address_cidrs: Vec::new(),
        credential_env: None,
    });
    let mut host = Host::real_for_tests();
    let grant = host.http_grant("proxy-refusal", p).unwrap();
    assert_eq!(
        send(&host, grant, request("http://127.0.0.1:43211/".into())).unwrap_err(),
        HttpFailure::before(HttpIssue::ProxyRefused)
    );
    worker.join().unwrap();
    let fixture = Fixture::new(|_| response(200, b"ok", &[]));
    let grant = host.http_grant("revoked", policy(fixture.port())).unwrap();
    send(&host, grant, request(fixture.url("/"))).unwrap();
    host.revoke(grant).unwrap();
    assert_eq!(
        send(&host, grant, request(fixture.url("/"))).unwrap_err(),
        HttpFailure::before(HttpIssue::Denied)
    );
    assert_eq!(fixture.peers.lock().unwrap().len(), 1);
}

#[test]
fn private_ca_tls_negotiates_h2_and_keeps_the_same_bounded_server_contract() {
    use base64::Engine;
    use http_body_util::BodyExt;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::temp_dir().join(format!(
        "rava-http-h2-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&directory).unwrap();
    let pem = |label: &str, bytes: &[u8]| {
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    };
    let certificate = directory.join("certificate.pem");
    let key = directory.join("key.pem");
    std::fs::write(
        &certificate,
        pem("CERTIFICATE", include_bytes!("../../tests/tls/server.der")),
    )
    .unwrap();
    std::fs::write(
        &key,
        pem(
            "PRIVATE KEY",
            include_bytes!("../../tests/tls/server-key.der"),
        ),
    )
    .unwrap();
    let ca = directory.join("ca.pem");
    std::fs::write(&ca, include_bytes!("../../tests/tls/ca.pem")).unwrap();
    let mut server_policy = HttpServerPolicy::loopback("127.0.0.1:0".parse().unwrap()).unwrap();
    server_policy.tls = Some(crate::http_server_policy::TlsFiles { certificate, key });
    server_policy.limits.h2_streams = 2;
    let fixture = Fixture::with_policy(server_policy, |r| response(200, r.path.as_bytes(), &[]));
    let address = fixture.server.addresses()[0];
    let mut host = Host::real_for_tests();
    let mut p =
        HttpPolicy::site(Origin::parse(&format!("https://127.0.0.1:{}", address.port())).unwrap());
    p.address_classes = vec![AddressClass::Loopback];
    p.tls_trust = TlsTrust::Certificates(ca.clone());
    let grant = host.http_grant("tls", p).unwrap();
    assert_eq!(
        send(
            &host,
            grant,
            request(format!("https://127.0.0.1:{}/host", address.port()))
        )
        .unwrap()
        .body,
        b"/host"
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut roots = rustls::RootCertStore::empty();
        for cert in rustls::pki_types::CertificateDer::pem_slice_iter(include_bytes!(
            "../../tests/tls/ca.pem"
        )) {
            roots.add(cert.unwrap()).unwrap();
        }
        let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        config.alpn_protocols = vec![b"h2".to_vec()];
        let stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let tls = tokio_rustls::TlsConnector::from(Arc::new(config))
            .connect(
                rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap(),
                stream,
            )
            .await
            .unwrap();
        assert_eq!(tls.get_ref().1.alpn_protocol(), Some(b"h2".as_slice()));
        let (mut sender, connection) = hyper::client::conn::http2::handshake(
            hyper_util::rt::TokioExecutor::new(),
            hyper_util::rt::TokioIo::new(tls),
        )
        .await
        .unwrap();
        let driver = tokio::spawn(connection);
        for path in ["/h2/one", "/h2/two"] {
            let request = http::Request::builder()
                .uri(format!("https://127.0.0.1:{}{path}", address.port()))
                .body(http_body_util::Empty::<bytes::Bytes>::new())
                .unwrap();
            let response = sender.send_request(request).await.unwrap();
            assert_eq!(response.version(), http::Version::HTTP_2);
            assert_eq!(
                response
                    .into_body()
                    .collect()
                    .await
                    .unwrap()
                    .to_bytes()
                    .as_ref(),
                path.as_bytes()
            );
        }
        drop(sender);
        driver.abort();
        let _ = driver.await;
    });
    drop(fixture);
    std::fs::remove_dir_all(directory).unwrap();
}
