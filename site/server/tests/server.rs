//! The site server end to end: an in-process server on an ephemeral port, a raw HTTP client,
//! and the command-line program.

use rava_site_server::app::{self, Config};
use rava_site_server::geo::{Locate, Place, Unknown};
use rava_site_server::usage::{Event, Recorder};
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).unwrap();
        let name: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = std::env::temp_dir().join(format!("site-server-it-{name}"));
        fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn make_site(root: &Path) {
    let page =
        |body: &str| format!("<html><head><title>t</title></head><body>{body}</body></html>");
    write(root, "index.html", &page("home"));
    write(root, "404.html", &page("not found page"));
    write(root, "docs/1/index.html", &page("docs one"));
    write(root, "docs/1/guides/x/index.html", &page("guide x"));
    write(root, "spec/0.0.2/index.html", &page("spec"));
    write(
        root,
        "search/index.html",
        &page(
            "<main><div class=\"prose\"><h1>Search</h1><form action=\"/search/\" method=\"get\"></form><div id=\"search-results\"></div></div></main>",
        ),
    );
    write(root, "consent/index.html", &page("choices"));
    write(root, "_next/static/a.js", "console.log(1)");
    write(root, "install.sh", "#!/bin/sh\necho hi\n");
    write(
        root,
        "versions.json",
        r#"{"releases":[{"version":"1"}],"languages":["0.0.2"],"latest":{"release":"1","language":"0.0.2"}}"#,
    );
    write(
        root,
        "search-index.json",
        r#"{"release":"1","entries":[
            {"url":"/docs/1/library/list/#reverse","title":"Rava.List: reverse","section":"Library","headings":[],"text":"Reverse a list <b>safely</b>."},
            {"url":"/install/","title":"Install","section":"Site","headings":["Downloads"],"text":"Download the release."}]}"#,
    );
    write(root.parent().unwrap(), "secret.txt", "secret");
}

struct Fixed;

impl Locate for Fixed {
    fn locate(&self, _address: IpAddr) -> Place {
        Place {
            country: Some("PT".into()),
            region: Some("Lisbon".into()),
        }
    }
}

struct Running {
    address: SocketAddr,
    recorder: Recorder,
    usage: PathBuf,
    _scratch: Scratch,
}

async fn start_with(locator: Box<dyn Locate>, forwarded: Option<&str>) -> Running {
    let scratch = Scratch::new();
    let site = scratch.path().join("site");
    make_site(&site);
    let releases = scratch.path().join("releases/1");
    fs::create_dir_all(&releases).unwrap();
    fs::write(
        releases.join("rava-1-aarch64-apple-darwin.tar.gz"),
        b"archive bytes",
    )
    .unwrap();
    let usage = scratch.path().join("usage");
    let config = Config {
        site,
        usage: usage.clone(),
        releases: Some(scratch.path().join("releases")),
        forwarded_header: forwarded.map(str::to_owned),
        secure_cookies: false,
    };
    let app = app::build(config, locator).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.router
                .into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    Running {
        address,
        recorder: app.recorder,
        usage,
        _scratch: scratch,
    }
}

async fn start() -> Running {
    start_with(Box::new(Unknown), None).await
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
    fn all(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .collect()
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn request(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Reply {
    let mut stream = TcpStream::connect(address).unwrap();
    let mut text = format!("{method} {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n");
    for (name, value) in headers {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() {
        text.push_str(&format!(
            "Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    text.push_str("\r\n");
    text.push_str(body);
    stream.write_all(text.as_bytes()).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("a complete response");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body);
    }
    Reply {
        status,
        headers,
        body,
    }
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line_end = data
            .windows(2)
            .position(|window| window == b"\r\n")
            .unwrap();
        let size =
            usize::from_str_radix(std::str::from_utf8(&data[..line_end]).unwrap().trim(), 16)
                .unwrap();
        data = &data[line_end + 2..];
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

fn get(address: SocketAddr, path: &str) -> Reply {
    request(address, "GET", path, &[], "")
}

fn events(running: &Running) -> Vec<Event> {
    let mut found = Vec::new();
    for entry in fs::read_dir(&running.usage).unwrap() {
        let path = entry.unwrap().path();
        if path
            .extension()
            .is_some_and(|extension| extension == "jsonl")
        {
            for line in fs::read_to_string(path).unwrap().lines() {
                found.push(serde_json::from_str(line).unwrap());
            }
        }
    }
    found.sort_by(|a: &Event, b: &Event| a.t.cmp(&b.t));
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pages_are_served_with_security_and_cache_headers() {
    let running = start().await;
    let page = get(running.address, "/");
    assert_eq!(page.status, 200);
    assert!(page.text().contains("home"));
    assert_eq!(
        page.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(page.header("cache-control"), Some("no-cache"));
    assert_eq!(page.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(page.header("x-frame-options"), Some("DENY"));
    assert!(
        page.header("content-security-policy")
            .unwrap()
            .contains("default-src 'self'")
    );
    let asset = get(running.address, "/_next/static/a.js");
    assert_eq!(
        asset.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert_eq!(
        asset.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(
        get(running.address, "/versions.json").header("content-type"),
        Some("application/json")
    );
    assert_eq!(
        get(running.address, "/install.sh").header("content-type"),
        Some("text/x-shellscript; charset=utf-8")
    );
    assert_eq!(get(running.address, "/docs/1/guides/x/").status, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_directory_without_its_slash_redirects_and_unknown_addresses_are_404() {
    let running = start().await;
    let moved = get(running.address, "/docs/1?x=1");
    assert_eq!(
        (moved.status, moved.header("location")),
        (308, Some("/docs/1/?x=1"))
    );
    let missing = get(running.address, "/nothing/here/");
    assert_eq!(missing.status, 404);
    assert!(missing.text().contains("not found page"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paths_cannot_climb_out_of_the_site() {
    let running = start().await;
    for path in [
        "/../secret.txt",
        "/%2e%2e/secret.txt",
        "/docs/../../secret.txt",
        "/%2E%2E%2Fsecret.txt",
        "/docs/1/..%5C..%5Csecret.txt",
    ] {
        let reply = get(running.address, path);
        assert_ne!(reply.status, 200, "{path}");
        assert!(!reply.text().contains("secret"), "{path}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_get_and_head_are_allowed_on_pages() {
    let running = start().await;
    let reply = request(running.address, "POST", "/", &[], "x=1");
    assert_eq!(
        (reply.status, reply.header("allow")),
        (405, Some("GET, HEAD"))
    );
    let head = request(running.address, "HEAD", "/", &[], "");
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn latest_redirects_to_the_newest_release_or_language() {
    let running = start().await;
    let docs = get(running.address, "/docs/latest/guides/x/?a=b");
    assert_eq!(
        (docs.status, docs.header("location")),
        (302, Some("/docs/1/guides/x/?a=b"))
    );
    assert_eq!(
        get(running.address, "/docs/latest").header("location"),
        Some("/docs/1/")
    );
    assert_eq!(
        get(running.address, "/spec/latest/").header("location"),
        Some("/spec/0.0.2/")
    );
    assert_eq!(get(running.address, "/docs/latestx/").status, 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_answers_as_json_and_as_a_page_without_javascript() {
    let running = start().await;
    let api = get(running.address, "/api/search?q=reverse%20list");
    let value: serde_json::Value = serde_json::from_slice(&api.body).unwrap();
    assert_eq!(value["results"][0]["url"], "/docs/1/library/list/#reverse");
    assert_eq!(value["results"].as_array().unwrap().len(), 1);
    let page = get(running.address, "/search/?q=reverse");
    assert!(page.text().contains("1 result") && page.text().contains("Rava.List: reverse"));
    assert!(
        page.text()
            .contains("<div id=\"search-results\"><section class=\"results\""),
        "the results go inside the element React does not hydrate"
    );
    assert!(
        page.text().contains("&lt;b&gt;safely&lt;/b&gt;"),
        "{}",
        page.text()
    );
    assert!(
        get(running.address, "/search/?q=zzzz")
            .text()
            .contains("No results")
    );
    let bare = get(running.address, "/search/");
    assert!(bare.text().contains("<form") && !bare.text().contains("class=\"results\""));
    assert_eq!(get(running.address, "/api/versions").status, 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_banner_shows_until_a_choice_is_made_and_offers_equal_buttons() {
    let running = start().await;
    let first = get(running.address, "/docs/1/");
    assert!(first.text().contains("class=\"consent\""));
    assert!(
        first
            .text()
            .contains("name=\"choice\" value=\"accept\">Accept")
            && first
                .text()
                .contains("name=\"choice\" value=\"reject\">Reject")
    );
    assert!(first.text().contains("name=\"return\" value=\"/docs/1/\""));
    assert!(
        first.all("set-cookie").is_empty(),
        "no cookie before a choice"
    );
    for choice in ["accept", "reject"] {
        let again = request(
            running.address,
            "GET",
            "/docs/1/",
            &[("Cookie", &format!("rava_consent={choice}"))],
            "",
        );
        assert!(!again.text().contains("class=\"consent\""), "{choice}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepting_sets_three_cookies_and_rejecting_sets_one_and_clears_the_rest() {
    let running = start().await;
    let accepted = request(
        running.address,
        "POST",
        "/consent/",
        &[],
        "choice=accept&return=%2Fdocs%2F1%2F",
    );
    assert_eq!(
        (accepted.status, accepted.header("location")),
        (303, Some("/docs/1/"))
    );
    let cookies = accepted.all("set-cookie");
    assert_eq!(cookies.len(), 3);
    assert!(
        cookies[0].starts_with("rava_consent=accept;") && cookies[0].contains("Max-Age=31536000")
    );
    assert!(cookies[1].starts_with("rava_visitor=") && cookies[1].contains("Max-Age=34560000"));
    assert!(cookies[2].starts_with("rava_session=") && !cookies[2].contains("Max-Age"));
    assert!(
        cookies
            .iter()
            .all(|cookie| cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"))
    );

    let visitor = "0123456789abcdef0123456789abcdef";
    let rejected = request(
        running.address,
        "POST",
        "/consent/",
        &[("Cookie", &format!("rava_visitor={visitor}"))],
        "choice=reject&return=%2F",
    );
    let cookies = rejected.all("set-cookie");
    assert!(cookies[0].starts_with("rava_consent=reject;"));
    assert!(
        cookies[1..]
            .iter()
            .all(|cookie| cookie.contains("Max-Age=0")),
        "{cookies:?}"
    );

    assert_eq!(
        request(running.address, "POST", "/consent/", &[], "choice=maybe").status,
        400
    );
    let elsewhere = request(
        running.address,
        "POST",
        "/consent/",
        &[],
        "choice=reject&return=https%3A%2F%2Fevil.example%2F",
    );
    assert_eq!(elsewhere.header("location"), Some("/privacy/"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn records_hold_the_full_request_and_identifiers_only_after_accept() {
    let running = start_with(Box::new(Fixed), None).await;
    let ua = "Mozilla/5.0 (Macintosh) AppleWebKit/605 Version/17 Safari/605";
    get_with(
        &running,
        "/docs/0.0.2-rc-5/",
        &[("User-Agent", ua), ("Referer", "https://example.org/a?b=c")],
    );
    let visitor = "0123456789abcdef0123456789abcdef";
    let session = "fedcba9876543210fedcba9876543210";
    get_with(
        &running,
        "/learn/",
        &[(
            "Cookie",
            &format!("rava_consent=accept; rava_visitor={visitor}; rava_session={session}"),
        )],
    );
    get_with(
        &running,
        "/learn/",
        &[(
            "Cookie",
            &format!("rava_consent=reject; rava_visitor={visitor}"),
        )],
    );
    get_with(
        &running,
        "/api/search?q=reverse",
        &[("User-Agent", "curl/8.4")],
    );
    running.recorder.flush().await;
    let all = events(&running);
    assert_eq!(all.len(), 4);
    let first = &all[0];
    assert_eq!(
        (first.addr.as_str(), first.method.as_str(), first.status),
        ("127.0.0.1", "GET", 404)
    );
    assert_eq!(first.path, "/docs/0.0.2-rc-5/");
    assert_eq!(first.version.as_deref(), Some("0.0.2-rc-5"));
    assert_eq!(
        (first.browser.as_str(), first.bot, first.kind.as_str()),
        ("Safari", false, "page")
    );
    assert_eq!(first.referrer.as_deref(), Some("https://example.org/a?b=c"));
    assert_eq!(first.user_agent.as_deref(), Some(ua));
    assert_eq!(
        (first.country.as_deref(), first.region.as_deref()),
        (Some("PT"), Some("Lisbon"))
    );
    assert_eq!(
        (
            first.consent.as_str(),
            first.visitor.clone(),
            first.session.clone()
        ),
        ("none", None, None)
    );
    assert_eq!(
        (
            all[1].consent.as_str(),
            all[1].visitor.as_deref(),
            all[1].session.as_deref()
        ),
        ("accepted", Some(visitor), Some(session))
    );
    assert_eq!(
        (all[2].consent.as_str(), all[2].visitor.clone()),
        ("rejected", None)
    );
    assert_eq!(
        (
            all[3].kind.as_str(),
            all[3].search.as_deref(),
            all[3].bot,
            all[3].browser.as_str()
        ),
        ("search", Some("reverse"), true, "curl")
    );
}

fn get_with(running: &Running, path: &str, headers: &[(&str, &str)]) -> Reply {
    request(running.address, "GET", path, headers, "")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepted_visitors_without_identifiers_receive_them_and_the_record_carries_them() {
    let running = start().await;
    let reply = get_with(&running, "/learn/", &[("Cookie", "rava_consent=accept")]);
    let cookies = reply.all("set-cookie");
    assert_eq!(cookies.len(), 2);
    let id = |cookie: &str| {
        cookie
            .split(';')
            .next()
            .unwrap()
            .split('=')
            .nth(1)
            .unwrap()
            .to_owned()
    };
    running.recorder.flush().await;
    let all = events(&running);
    assert_eq!(all[0].visitor.as_deref(), Some(id(cookies[0]).as_str()));
    assert_eq!(all[0].session.as_deref(), Some(id(cookies[1]).as_str()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downloads_are_recorded_by_version_platform_and_role() {
    let running = start().await;
    let archive = get(
        running.address,
        "/releases/1/rava-1-aarch64-apple-darwin.tar.gz",
    );
    assert_eq!(
        (archive.status, archive.body.as_slice()),
        (200, b"archive bytes".as_slice())
    );
    get(running.address, "/install.sh");
    get(running.address, "/releases/1/missing.tar.gz");
    running.recorder.flush().await;
    let all = events(&running);
    let download = all[0].download.as_ref().unwrap();
    assert_eq!(
        (
            all[0].kind.as_str(),
            download.role.as_str(),
            download.version.as_deref(),
            download.platform.as_deref()
        ),
        (
            "download",
            "archive",
            Some("1"),
            Some("aarch64-apple-darwin")
        )
    );
    assert_eq!(all[1].download.as_ref().unwrap().role, "installer");
    assert_eq!(all[2].status, 404);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_client_address_comes_from_the_forwarded_header_only_when_the_operator_names_it() {
    let direct = start().await;
    get_with(
        &direct,
        "/",
        &[("X-Forwarded-For", "203.0.113.7, 10.0.0.1")],
    );
    direct.recorder.flush().await;
    assert_eq!(events(&direct)[0].addr, "127.0.0.1");
    let proxied = start_with(Box::new(Unknown), Some("x-forwarded-for")).await;
    get_with(
        &proxied,
        "/",
        &[("X-Forwarded-For", "203.0.113.7, 10.0.0.1")],
    );
    get_with(&proxied, "/", &[("X-Forwarded-For", "not an address")]);
    proxied.recorder.flush().await;
    let all = events(&proxied);
    assert_eq!(
        (all[0].addr.as_str(), all[1].addr.as_str()),
        ("203.0.113.7", "127.0.0.1")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usage_files_are_private_to_their_owner() {
    use std::os::unix::fs::PermissionsExt;
    let running = start().await;
    get(running.address, "/");
    running.recorder.flush().await;
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&running.usage), 0o700);
    for entry in fs::read_dir(&running.usage).unwrap() {
        assert_eq!(mode(&entry.unwrap().path()), 0o600);
    }
}

fn program() -> Command {
    Command::new(env!("CARGO_BIN_EXE_site-server"))
}

#[test]
fn serve_refuses_to_start_without_its_grants() {
    for arguments in [
        vec!["serve"],
        vec!["serve", "--site", "/nonexistent", "--usage", "/tmp/u"],
        vec![
            "serve",
            "--site",
            "/nonexistent",
            "--usage",
            "/tmp/u",
            "--listen",
            "127.0.0.1:0",
        ],
    ] {
        let output = program().args(&arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(
            message.contains("site-server:") && message.contains("usage:"),
            "{message}"
        );
    }
    let output = program()
        .args([
            "serve",
            "--site",
            "/x",
            "--usage",
            "/u",
            "--listen",
            "not-an-address",
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("--listen"));
    let output = program().args(["serve", "--bogus"]).output().unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown option --bogus"));
}

#[test]
fn report_and_forget_work_on_a_usage_folder() {
    let scratch = Scratch::new();
    let line = |addr: &str, visitor: &str| {
        let event = Event {
            t: "2026-10-11T10:00:00Z".into(),
            addr: addr.into(),
            method: "GET".into(),
            path: "/docs/1/".into(),
            status: 200,
            kind: "page".into(),
            browser: "Safari".into(),
            consent: "accepted".into(),
            visitor: Some(visitor.into()),
            country: Some("PT".into()),
            ..Event::default()
        };
        serde_json::to_string(&event).unwrap() + "\n"
    };
    fs::write(
        scratch.path().join("2026-10-11.jsonl"),
        line("203.0.113.1", "v1") + &line("198.51.100.2", "v2"),
    )
    .unwrap();
    let usage = scratch.path().to_str().unwrap();
    let report = program()
        .args(["report", "--usage", usage])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&report.stdout);
    assert!(
        report.status.success() && text.contains("Requests          2") && text.contains("PT"),
        "{text}"
    );
    let neither = program()
        .args(["forget", "--usage", usage])
        .output()
        .unwrap();
    assert_eq!(neither.status.code(), Some(2));
    let forgotten = program()
        .args(["forget", "--usage", usage, "--visitor", "v1"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&forgotten.stdout).contains("removed 1 records from 1 files"));
    let after = program()
        .args(["report", "--usage", usage])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&after.stdout).contains("Requests          1"));
}
