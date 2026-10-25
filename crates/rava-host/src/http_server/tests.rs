use super::*;
use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::atomic::{AtomicU64, Ordering},
};

fn policy() -> HttpServerPolicy {
    let mut policy = HttpServerPolicy::loopback("127.0.0.1:0".parse().unwrap()).unwrap();
    policy.limits.drain = Duration::from_secs(1);
    policy
}
fn exchange(address: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(3)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    stream.write_all(request).unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    bytes
}
fn incoming(server: &Server) -> Arrived {
    match server.accept(Duration::from_secs(3)).unwrap() {
        Accepted::Arrived(arrived) => arrived,
        _ => panic!("request was not admitted"),
    }
}
fn text(body: &[u8]) -> Response {
    Response {
        status: 200,
        headers: vec![("content-type".into(), b"text/plain".to_vec())],
        body: body.to_vec(),
        compress: true,
    }
}

#[test]
fn serves_request_data_with_duplicates_and_single_reply_ownership() {
    let server = Server::bind(policy()).unwrap();
    let address = server.addresses()[0];
    let client = std::thread::spawn(move || {
        exchange(address,b"POST /a%2Fb?x=1&x=&y=a+b HTTP/1.1\r\nHost: local\r\nX-Test: first\r\nX-Test: second\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc")
    });
    let arrived = incoming(&server);
    assert_eq!(arrived.request.method, Method::Post);
    assert_eq!(arrived.request.path, "/a%2Fb");
    assert_eq!(
        arrived.request.query,
        [
            ("x".into(), "1".into()),
            ("x".into(), "".into()),
            ("y".into(), "a b".into())
        ]
    );
    assert_eq!(
        arrived
            .request
            .headers
            .iter()
            .filter(|(name, _)| name == "x-test")
            .map(|(_, v)| v.as_slice())
            .collect::<Vec<_>>(),
        [b"first".as_slice(), b"second".as_slice()]
    );
    assert_eq!(arrived.request.body, b"abc");
    arrived.reply.respond(text(b"received")).unwrap();
    let response = String::from_utf8(client.join().unwrap()).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.ends_with("received"));
    assert_eq!(server.report().served, 1);
}

#[test]
fn one_hundred_clients_are_served_with_bounded_workers() {
    let mut policy = policy();
    policy.limits.workers = 6;
    policy.limits.maximum_requests = Some(100);
    let server = Server::bind(policy).unwrap();
    let address = server.addresses()[0];
    let dispatcher = server.acquire_dispatcher().unwrap();
    assert!(matches!(
        server.accept(Duration::ZERO),
        Err(ServerIssue::Busy)
    ));
    let responses = AtomicU64::new(0);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            let dispatcher = &dispatcher;
            scope.spawn(move || {
                loop {
                    match dispatcher.accept(Duration::from_secs(1)).unwrap() {
                        Accepted::Arrived(arrived) => arrived.reply.respond(text(b"ok")).unwrap(),
                        Accepted::Idle => continue,
                        Accepted::Stopped => break,
                    }
                }
            });
        }
        for _ in 0..100 {
            let responses = &responses;
            scope.spawn(move || {
                let response = exchange(
                    address,
                    b"GET / HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n",
                );
                assert!(
                    response.starts_with(b"HTTP/1.1 200"),
                    "{}",
                    String::from_utf8_lossy(&response)
                );
                assert!(response.ends_with(b"ok"));
                responses.fetch_add(1, Ordering::AcqRel);
            });
        }
    });
    assert_eq!(responses.load(Ordering::Acquire), 100);
    let report = server.report();
    assert_eq!(
        (report.accepted, report.served, report.status_classes),
        (100, 100, [100, 0, 0, 0])
    );
    assert_eq!(report.reason, StopReason::MaximumRequests);
}

#[test]
fn framing_conflicts_encoded_invalid_paths_and_upgrades_never_reach_handlers() {
    let server = Server::bind(policy()).unwrap();
    for request in [
        "POST / HTTP/1.1\r\nHost: local\r\nContent-Length: 0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        "POST / HTTP/1.1\r\nHost: local\r\nTransfer-Encoding: chunked\r\nContent-Length: 0\r\n\r\n0\r\n\r\n",
        "POST / HTTP/1.1\r\nHost: local\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        "GET /%ff HTTP/1.1\r\nHost: local\r\n\r\n",
        "GET /% HTTP/1.1\r\nHost: local\r\n\r\n",
        "GET http://local/ HTTP/1.1\r\nHost: local\r\n\r\n",
        "GET / HTTP/1.1\r\nHost: local\r\nUpgrade: websocket\r\n\r\n",
    ] {
        let response = exchange(server.addresses()[0], request.as_bytes());
        assert!(
            response.starts_with(b"HTTP/1.1 400"),
            "{}",
            String::from_utf8_lossy(&response)
        );
    }
    assert!(matches!(server.accept(Duration::ZERO), Ok(Accepted::Idle)));
    assert_eq!(server.report().accepted, 0);
}

#[test]
fn dropping_reply_settles_503_and_returns_all_request_reservations() {
    let server = Server::bind(policy()).unwrap();
    let address = server.addresses()[0];
    let client = std::thread::spawn(move || {
        exchange(
            address,
            b"GET / HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n",
        )
    });
    drop(incoming(&server));
    assert!(client.join().unwrap().starts_with(b"HTTP/1.1 503"));
    server.stop(StopReason::Requested);
    let end = Instant::now() + Duration::from_secs(2);
    while !server.is_drained() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(server.is_drained());
    assert_eq!(server.shared.bytes.used(), 0);
    assert_eq!(server.report().cancellations, 1);
}

#[test]
fn oversized_headers_and_bodies_are_refused_without_waiting_for_the_body() {
    let mut policy = policy();
    policy.limits.header_bytes = 256;
    policy.limits.request_bytes = 10;
    let server = Server::bind(policy).unwrap();
    let response = exchange(
        server.addresses()[0],
        b"POST / HTTP/1.1\r\nHost: local\r\nContent-Length: 11\r\n\r\n",
    );
    assert!(response.starts_with(b"HTTP/1.1 413"));
    let request = format!(
        "GET / HTTP/1.1\r\nHost: local\r\nX-Huge: {}\r\n\r\n",
        "a".repeat(300)
    );
    let response = exchange(server.addresses()[0], request.as_bytes());
    assert!(response.starts_with(b"HTTP/1.1 431"));
    assert_eq!(server.report().accepted, 0);
}

#[test]
fn aggregate_budget_refuses_connection_before_allocating_protocol_buffers() {
    let mut policy = policy();
    policy.limits.in_flight_bytes = 1;
    let server = Server::bind(policy).unwrap();
    let mut stream = TcpStream::connect(server.addresses()[0]).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let mut byte = [0];
    assert!(matches!(stream.read(&mut byte), Ok(0)));
    assert_eq!(server.shared.bytes.used(), 0);
}

#[test]
fn atomic_binding_closes_preceding_sockets_on_a_later_failure() {
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let available = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let free = available.local_addr().unwrap();
    drop(available);
    let mut policy = policy();
    policy.listen = vec![free, occupied.local_addr().unwrap()];
    assert!(matches!(
        Server::bind(policy),
        Err(ServerIssue::AddressInUse)
    ));
    assert!(std::net::TcpListener::bind(free).is_ok());
}

#[test]
fn request_deadline_cancels_handler_context_and_stops_response_commitment() {
    let mut policy = policy();
    policy.limits.request_timeout = Duration::from_millis(200);
    let server = Server::bind(policy).unwrap();
    let address = server.addresses()[0];
    let client = std::thread::spawn(move || {
        exchange(
            address,
            b"GET / HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n",
        )
    });
    let arrived = incoming(&server);
    assert!(client.join().unwrap().starts_with(b"HTTP/1.1 503"));
    assert!(arrived.request.context.check().is_err());
    assert!(arrived.reply.respond(text(b"too late")).is_err());
}

#[test]
fn launch_policy_roundtrip_retains_listen_peers_tls_paths_and_limits() {
    use crate::policy::{self, DocumentInput, Inputs};
    let input = Inputs {
        document: Some(DocumentInput {
            name: "launch.toml".into(),
            base: Some("/tmp/app".into()),
            text: r#"
schema = 2
profile = "local-v1"
[bindings]
on = "server"
[grants.server]
kind = "http-server"
listen = ["127.0.0.1:0", "[::1]:0"]
peers = ["loopback", "10.0.0.0/8"]
workers = 6
maximum_requests = 12
tls = {certificate = "tls/cert.pem", key = "tls/key.pem"}
"#
            .into(),
        }),
        ..Default::default()
    };
    let parameters = [("on".into(), "Rava.HttpServer.HttpListener".into())];
    let first = policy::evaluate(&input, &parameters).unwrap();
    let selected = first.selections.http_servers["server"].clone();
    assert_eq!(selected.limits.workers, 6);
    assert_eq!(
        selected.tls.as_ref().unwrap().key,
        std::path::Path::new("/tmp/app/tls/key.pem")
    );
    let second = policy::evaluate(
        &Inputs {
            document: Some(DocumentInput {
                name: "resolved".into(),
                text: first.document,
                base: None,
            }),
            ..Default::default()
        },
        &parameters,
    )
    .unwrap();
    assert_eq!(second.selections.http_servers["server"], selected);
}

#[test]
fn shorthand_refuses_non_loopback_and_resolved_policy_is_complete() {
    use crate::policy::{self, DocumentInput, Flag, FlagKind, Inputs};
    let parameters = [("on".into(), "Rava.HttpServer.HttpListener".into())];
    for address in ["127.0.0.1:0", "[::1]:8080"] {
        let evaluated = policy::evaluate(
            &Inputs {
                flags: vec![Flag::parse(FlagKind::Listen, &format!("on={address}")).unwrap()],
                ..Default::default()
            },
            &parameters,
        )
        .unwrap();
        let parsed = policy::evaluate(
            &Inputs {
                document: Some(DocumentInput {
                    name: "resolved".into(),
                    text: evaluated.document,
                    base: None,
                }),
                ..Default::default()
            },
            &parameters,
        )
        .unwrap();
        assert_eq!(parsed.selections.http_servers.len(), 1);
    }
    for address in ["0.0.0.0:80", "example.com:80", "[::]:80"] {
        assert!(
            policy::evaluate(
                &Inputs {
                    flags: vec![Flag::parse(FlagKind::Listen, &format!("on={address}")).unwrap()],
                    ..Default::default()
                },
                &parameters
            )
            .is_err()
        );
    }
}
