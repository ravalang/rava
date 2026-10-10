use rava_host::{Host, Kind, Persistence, Request};
fn request(root: &str, maximum: usize) -> Request {
    Request {
        file_policy: None,
        provider: None,
        name: "application".into(),
        kind: Kind::ApplicationUrls,
        root: Some(root.into()),
        maximum,
        persistence: Persistence::Written,
    }
}
#[test]
fn namespaces_are_lexical_grants_and_never_open_directories() {
    let mut host = Host::real();
    let g = host
        .grant(request("/this-namespace-does-not-exist-on-disk/", 4096))
        .unwrap();
    assert_eq!(
        host.application_urls(g).unwrap(),
        ("/this-namespace-does-not-exist-on-disk/", 4096)
    );
    let other = Host::memory();
    assert!(other.application_urls(g).is_err());
    host.revoke(g).unwrap();
    assert!(host.application_urls(g).is_err());
}
#[test]
fn invalid_namespace_and_budget_are_denied() {
    for root in [
        "",
        "relative/",
        "//host/",
        "/app",
        "/app/../",
        "/app/%2e/",
        "/app/\\evil/",
        "/app/\n/",
    ] {
        assert!(
            Host::memory().grant(request(root, 4096)).is_err(),
            "{root:?}"
        );
    }
    for maximum in [0, 4097] {
        assert!(Host::memory().grant(request("/app/", maximum)).is_err());
    }
}
