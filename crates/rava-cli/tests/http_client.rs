//! `Rava.HttpClient` against local servers on both engines: a request round trip that the host
//! frames, a redirect returned as a response, refusals before any network work, streamed
//! uploads and responses, narrowing, and `--site`.
#![cfg(unix)]
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    process::{Command, Output},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

const HELPERS: &str = "def text(of bytes of Bytes) ret String =
  return when call decode utf8(from: bytes)
    is perfect with value then
      yield value
    is imperfect with _ then
      yield \"?\"

def number(of value of Nat) ret String =
  return call Strings.render natural(value: value, base: Strings.NumberBase.Decimal)

def issue(of failure of HttpClient.HttpFailure) ret String =
  let reason be when failure.reason
    is HttpClient.HttpIssue.OriginNotGranted then
      yield \"OriginNotGranted\"
    is HttpClient.HttpIssue.MethodNotGranted then
      yield \"MethodNotGranted\"
    is HttpClient.HttpIssue.AddressRefused then
      yield \"AddressRefused\"
    is HttpClient.HttpIssue.Denied then
      yield \"Denied\"
    is anything then
      yield \"other\"
  let commitment be when failure.context.commitment
    is HttpClient.Commitment.NotSubmitted then
      yield \"NotSubmitted\"
    is HttpClient.Commitment.Unknown then
      yield \"Unknown\"
  return call concatenate(left: reason, right: call concatenate(left: \" \", right: commitment))

def read all(from reader of IO.Reader of (HttpClient.HttpIssue, HttpClient.HttpIssue)) ret String requires [Network] =
  return when call HttpClient.read from response(from: reader, maximum: 65536, wait: IO.Wait.Unbounded)
    is perfect with chunk then
      yield when chunk
        is present with bytes then
          yield call concatenate(left: call text(of: bytes), right: call read all(from: reader))
        is absent then
          yield \"\"
    is imperfect with _ then
      yield \"!\"

def address(of text of String) ret Outcome of Urls.Url because String =
  return when call Urls.parse url(from: text)
    is perfect with value then
      yield perfect with value
    is imperfect with _ then
      yield imperfect with \"bad url\"
";

fn program(body: &str) -> String {
    format!(
        "domain Fetch
import Rava.Http as Http
import Rava.HttpClient as HttpClient
import Rava.IO as IO
import Rava.String as Strings
import Rava.Url as Urls

{HELPERS}
{body}"
    )
}

/// A GET with one header of the program's own; the response shows its status and body.
const GET: &str = "def main(web of HttpClient.HttpGrant) ret String requires [Network] =
  let url be when call address(of: \"BASE/items\")
    is perfect with value then
      yield value
    is imperfect with problem then
      return problem
  let name be when call Http.header name(from: \"x-test\")
    is perfect with value then
      yield value
    is imperfect with _ then
      return \"bad name\"
  let value be when call Http.header value(from: \"one\")
    is perfect with found then
      yield found
    is imperfect with _ then
      return \"bad value\"
  let request be HttpClient.Request { method: HttpClient.Method.Get, url: url, headers: [Http.Header { name: name, value: value }], body: call encode utf8(from: \"\") }
  return when call HttpClient.send request(request: request, using: web, wait: IO.Wait.Unbounded)
    is perfect with response then
      yield call concatenate(left: call number(of: response.status), right: call concatenate(left: \" \", right: call text(of: response.body)))
    is imperfect with failure then
      yield call issue(of: failure)
";

/// A redirect is a response, and `redirect target` resolves its location.
const REDIRECT: &str = "def main(web of HttpClient.HttpGrant) ret String requires [Network] =
  let url be when call address(of: \"BASE/start\")
    is perfect with value then
      yield value
    is imperfect with problem then
      return problem
  let request be HttpClient.Request { method: HttpClient.Method.Get, url: url, headers: [], body: call encode utf8(from: \"\") }
  return when call HttpClient.send request(request: request, using: web, wait: IO.Wait.Unbounded)
    is perfect with response then
      yield when call HttpClient.redirect target(status: response.status, headers: response.headers, from: url)
        is present with target then
          yield call concatenate(left: call number(of: response.status), right: call concatenate(left: \" \", right: call Urls.render url(value: target)))
        is absent then
          yield \"no target\"
    is imperfect with failure then
      yield call issue(of: failure)
";

/// An upload of two pieces, then the streamed response.
const UPLOAD: &str = "def main(web of HttpClient.HttpGrant) ret String requires [Network] =
  let url be when call address(of: \"BASE/upload\")
    is perfect with value then
      yield value
    is imperfect with problem then
      return problem
  let request be HttpClient.Request { method: HttpClient.Method.Put, url: url, headers: [], body: call encode utf8(from: \"\") }
  return when call HttpClient.open upload(request: request, length: absent, using: web, wait: IO.Wait.Unbounded)
    is perfect with upload then
      let first be when call HttpClient.write to upload(content: call encode utf8(from: \"abc\"), to: upload.body, wait: IO.Wait.Unbounded)
        is perfect with _ then
          yield true
        is anything then
          yield false
      let second be when call HttpClient.write to upload(content: call encode utf8(from: \"defg\"), to: upload.body, wait: IO.Wait.Unbounded)
        is perfect with _ then
          yield true
        is anything then
          yield false
      let sent be when call HttpClient.flush upload(writer: upload.body, wait: IO.Wait.Unbounded)
        is perfect with receipt then
          yield receipt.sent
        is anything then
          yield 0
      yield when call HttpClient.finish upload(upload: upload, wait: IO.Wait.Unbounded)
        is perfect with response then
          let body be call read all(from: response.body)
          let closed be when call HttpClient.close response reader(reader: response.body)
            is perfect with _ then
              yield \"closed\"
            is anything then
              yield \"not closed\"
          yield call concatenate(left: call number(of: sent), right: call concatenate(left: \" \", right: call concatenate(left: body, right: call concatenate(left: \" \", right: closed))))
        is imperfect with failure then
          yield call issue(of: failure)
    is imperfect with failure then
      yield call issue(of: failure)
";

/// A narrowed grant that may only GET refuses a POST before any network work.
const NARROWED: &str = "def main(web of HttpClient.HttpGrant) ret String requires [Network] =
  let url be when call address(of: \"BASE/\")
    is perfect with value then
      yield value
    is imperfect with problem then
      return problem
  let narrowed be when call HttpClient.restrict http(methods: [HttpClient.Method.Get], actions: [HttpClient.HttpAction.Request, HttpClient.HttpAction.ReceiveBody], from: web)
    is perfect with grant then
      yield grant
    is imperfect with _ then
      return \"not narrowed\"
  let request be HttpClient.Request { method: HttpClient.Method.Post, url: url, headers: [], body: call encode utf8(from: \"x\") }
  return when call HttpClient.send request(request: request, using: narrowed, wait: IO.Wait.Unbounded)
    is perfect with _ then
      yield \"sent\"
    is imperfect with failure then
      yield call issue(of: failure)
";

/// A server that answers `connections` requests with `respond`, and sends back each request's
/// head and body.
fn server(
    connections: usize,
    respond: fn(&str, &[u8]) -> String,
) -> (u16, mpsc::Receiver<(String, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(connections) {
            let Ok(stream) = stream else { continue };
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            let mut line = String::new();
            while line != "\r\n" {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                head.push_str(&line);
            }
            let lower = head.to_ascii_lowercase();
            let mut body = Vec::new();
            if let Some(length) = lower
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .and_then(|n| n.trim().parse::<usize>().ok())
            {
                body.resize(length, 0);
                let _ = reader.read_exact(&mut body);
            } else if lower.contains("transfer-encoding: chunked") {
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    let size = usize::from_str_radix(line.trim(), 16).unwrap();
                    let mut piece = vec![0; size + 2];
                    reader.read_exact(&mut piece).unwrap();
                    if size == 0 {
                        break;
                    }
                    body.extend_from_slice(&piece[..size]);
                }
            }
            let reply = respond(&head, &body);
            let _ = reader.get_mut().write_all(reply.as_bytes());
            let _ = sender.send((head, body));
        }
    });
    (port, receiver)
}

fn reply(status: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new(port: u16) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-http-client-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(
            root.join("web.toml"),
            format!(
                "schema = 2\nprofile = \"local-v1\"\n[bindings]\nweb = \"web\"\n[grants.web]\nkind = \"http-client\"\norigins = [\"http://127.0.0.1:{port}\"]\nschemes = [\"http\"]\nmethods = [\"GET\", \"POST\", \"PUT\"]\nactions = [\"request\", \"send-body\", \"receive-body\"]\naddress_classes = [\"loopback\"]\n"
            ),
        )
        .unwrap();
        Self { root, bundle }
    }
    fn write(&self, name: &str, body: &str, base: &str) {
        fs::write(self.root.join(name), program(&body.replace("BASE", base))).unwrap();
    }
    fn rava(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.root)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle)
            .args(args)
            .output()
            .unwrap()
    }
    /// The program's output on both engines, which must agree.
    fn both(&self, program: &str, launch: &[&str]) -> String {
        let mut seen = None;
        for action in ["reference", "run"] {
            let mut args = vec![action, program];
            args.extend_from_slice(launch);
            let output = self.rava(&args);
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert!(output.status.success(), "{action}: {stderr}");
            if let Some(previous) = &seen {
                assert_eq!(&stdout, previous, "{action} differs");
            }
            seen = Some(stdout);
        }
        seen.unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_request_round_trips_and_the_host_owns_the_framing_on_both_engines() {
    let (port, heads) = server(2, |_, _| reply("200 OK", "", "hello"));
    let fixture = Fixture::new(port);
    fixture.write("get.rava", GET, &format!("http://127.0.0.1:{port}"));
    assert_eq!(
        fixture.both("get.rava", &["--grants", "web.toml"]),
        "200 hello"
    );
    for _ in 0..2 {
        let (head, _) = heads.recv_timeout(Duration::from_secs(10)).unwrap();
        let head = head.to_ascii_lowercase();
        assert!(head.starts_with("get /items http/1.1\r\n"), "{head}");
        assert!(head.contains("x-test: one"), "{head}");
        assert!(head.contains(&format!("host: 127.0.0.1:{port}")), "{head}");
        assert!(head.contains("accept-encoding: gzip, deflate"), "{head}");
    }
}

#[test]
fn a_redirect_is_a_response_whose_target_resolves_on_both_engines() {
    let (port, _heads) = server(2, |_, _| reply("302 Found", "Location: /next?x=1\r\n", ""));
    let fixture = Fixture::new(port);
    fixture.write(
        "redirect.rava",
        REDIRECT,
        &format!("http://127.0.0.1:{port}"),
    );
    assert_eq!(
        fixture.both("redirect.rava", &["--grants", "web.toml"]),
        format!("302 http://127.0.0.1:{port}/next?x=1")
    );
}

#[test]
fn an_ungranted_origin_and_a_narrowed_method_are_refused_before_any_network_work() {
    let (port, heads) = server(1, |_, _| reply("200 OK", "", ""));
    let fixture = Fixture::new(port);
    fixture.write("other.rava", GET, &format!("http://127.0.0.2:{port}"));
    assert_eq!(
        fixture.both("other.rava", &["--grants", "web.toml"]),
        "OriginNotGranted NotSubmitted"
    );
    fixture.write(
        "narrowed.rava",
        NARROWED,
        &format!("http://127.0.0.1:{port}"),
    );
    assert_eq!(
        fixture.both("narrowed.rava", &["--grants", "web.toml"]),
        "MethodNotGranted NotSubmitted"
    );
    assert!(heads.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn an_upload_streams_and_its_response_is_read_through_a_reader_on_both_engines() {
    let (port, received) = server(2, |_, body| {
        reply("201 Created", "", &body.len().to_string())
    });
    let fixture = Fixture::new(port);
    fixture.write("upload.rava", UPLOAD, &format!("http://127.0.0.1:{port}"));
    assert_eq!(
        fixture.both("upload.rava", &["--grants", "web.toml"]),
        "7 7 closed"
    );
    for _ in 0..2 {
        let (head, body) = received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(body, b"abcdefg");
        assert!(
            head.to_ascii_lowercase()
                .contains("transfer-encoding: chunked"),
            "{head}"
        );
    }
}

#[test]
fn a_site_flag_grants_public_addresses_only() {
    let (port, heads) = server(1, |_, _| reply("200 OK", "", ""));
    let fixture = Fixture::new(port);
    fixture.write("get.rava", GET, &format!("http://127.0.0.1:{port}"));
    let site = format!("web=http://127.0.0.1:{port}");
    assert_eq!(
        fixture.both("get.rava", &["--site", &site]),
        "AddressRefused NotSubmitted"
    );
    assert!(heads.recv_timeout(Duration::from_millis(300)).is_err());
    let plan = fixture.rava(&["plan", "get.rava", "--grants", "web.toml"]);
    let shown = String::from_utf8_lossy(&plan.stdout);
    assert!(
        plan.status.success(),
        "{}",
        String::from_utf8_lossy(&plan.stderr)
    );
    assert!(shown.contains("http-client grant `web`"), "{shown}");
    assert!(shown.contains("  addresses loopback"), "{shown}");
    assert!(
        shown.contains("169.254.169.254 (pinned table protected-v1)"),
        "{shown}"
    );
}
