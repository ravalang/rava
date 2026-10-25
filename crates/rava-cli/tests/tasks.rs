#[path = "support/task_evidence.rs"]
mod task_evidence;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new(source: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-tasks-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("main.rava"), source).unwrap();
        fs::write(path.join("rava.toml"),"[project]\nname='tasks'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants.workers]\nkind='task'\nmaximum_tasks=4\n[grants.state]\nkind='state'\nmaximum_cells=8\n[modules]\nTaskExample='main.rava'\n").unwrap();
        Self(path)
    }
    fn command(&self, action: &str, extra: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        command
            .arg(action)
            .arg("--manifest")
            .arg(self.0.join("rava.toml"))
            .args(extra)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("RAVA_") {
                command.env_remove(k);
            }
            let _ = v;
        }
        for (k, v) in env {
            command.env(k, v);
        }
        let mut child = command.spawn().unwrap();
        let started = Instant::now();
        loop {
            if child.try_wait().unwrap().is_some() {
                return child.wait_with_output().unwrap();
            }
            if started.elapsed() > Duration::from_secs(45) {
                child.kill().unwrap();
                let output = child.wait_with_output().unwrap();
                panic!("task command timed out: {:?}", output);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn both(&self, grants: &[&str], env: &[(&str, &str)]) -> Vec<u8> {
        let check = self.command("check", &[], env);
        assert!(
            check.status.success(),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
        let a = self.command("reference", grants, env);
        assert!(a.status.success(), "{}", String::from_utf8_lossy(&a.stderr));
        let b = self.command("run", grants, env);
        assert!(b.status.success(), "{}", String::from_utf8_lossy(&b.stderr));
        assert_eq!(a.stdout, b.stdout);
        let source = fs::read_to_string(self.0.join("main.rava")).unwrap();
        task_evidence::record(&source, "reference", &a.stdout);
        task_evidence::record(&source, "native", &b.stdout);
        assert!(a.stderr.is_empty());
        assert!(b.stderr.is_empty());
        a.stdout
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const EFFECTS: &str = "FileRead,FileWrite,Network,Clock,Random,Console,State,Task";
fn program(body: &str) -> String {
    format!(
        "domain TaskExample\ndef main(using workers of TaskAuthority) ret Bool requires [{EFFECTS}] =\n{}\n",
        body.lines()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}
#[test]
fn collect_all_native_and_reference() {
    let f = Fixture::new(include_str!("../../../examples/tasks/collect.rava"));
    assert_eq!(f.both(&["--grant", "using=workers"], &[]), b"true\n");
}
#[test]
fn fail_fast_and_zero_have_indexed_progress() {
    let source = program(
        r#"let first be function() ret Outcome of Int because String =
  return perfect with 7
let second be function() ret Outcome of Int because String =
  return imperfect with "review"
let third be function() ret Outcome of Int because String =
  return perfect with 9
let jobs be [first, second, third]
let report be call run until imperfect(in: jobs, maximum: 1, using: workers)
let zero be call run until imperfect(in: jobs, maximum: 0, using: workers)
return when report.state
  is TaskStop.Imperfect with failed_index then
    yield failed_index is call index(value: 1) and report.progress.total is 3 and call size(of: report.progress.settled) is 2 and report.progress.unstarted is [call index(value: 2)] and zero.state is TaskStop.InvalidLimit and call size(of: zero.progress.unstarted) is 3
  otherwise
    yield false"#,
    );
    assert_eq!(
        Fixture::new(&source).both(&["--grant", "using=workers"], &[]),
        b"true\n"
    );
}
#[test]
fn nested_task_under_one_permit() {
    let source = program(&format!(
        r#"let outer be function() ret Outcome of Int because String requires [{EFFECTS}] =
  let inner be function() ret Outcome of Int because String =
    return perfect with 42
  return when call run tasks(in: [inner], maximum: 1, using: workers)
    is perfect with values then
      yield when values
        has first as head and rest as tail then
          yield head
        is empty then
          yield imperfect with "empty"
    is imperfect with issue then
      yield imperfect with "nested"
return when call run tasks(in: [outer], maximum: 1, using: workers)
  is perfect with values then
    yield values is [perfect with 42]
  is imperfect with issue then
    yield false"#
    ));
    let f = Fixture::new(&source);
    let manifest = fs::read_to_string(f.0.join("rava.toml")).unwrap();
    fs::write(
        f.0.join("rava.toml"),
        manifest.replace("maximum_tasks=4", "maximum_tasks=1"),
    )
    .unwrap();
    assert_eq!(f.both(&["--grant", "using=workers"], &[]), b"true\n");
}
#[test]
fn task_local_cell_and_encoded_bytes() {
    let source = format!(
        r#"domain TaskExample
def main(using workers of TaskAuthority, state state of State) ret Bool requires [{EFFECTS}] =
  let bytes be call encode utf8(from: "retained")
  let work be function() ret Outcome of Bytes because String requires [State] =
    let cell be call new cell(value: bytes, using: state)
    return perfect with call read cell(from: cell)
  return when call run tasks(in: [work,work], maximum: 2, using: workers)
    is perfect with values then
      yield values is [perfect with bytes,perfect with bytes]
    is imperfect with issue then
      yield false
"#
    );
    assert_eq!(
        Fixture::new(&source).both(&["--grant", "using=workers", "--grant", "state=state"], &[]),
        b"true\n"
    );
}
#[test]
fn native_worker_fault_becomes_host_interruption() {
    let source = program(
        r#"let work be function() ret Outcome of Int because String =
  return perfect with (1000000000 * 1000000000)
return when call run tasks(in: [work], maximum: 1, using: workers)
  is perfect with values then
    yield false
  is imperfect with issue then
    yield when issue
      is TaskIssue.HostInterruption with interrupted then
        yield call size(of: interrupted.progress.interrupted) is 1 and call size(of: interrupted.progress.settled) is 0
      otherwise
        yield false"#,
    );
    assert_eq!(
        Fixture::new(&source).both(&["--grant", "using=workers"], &[("RAVA_MAX_BITS", "32")]),
        b"true\n"
    );
}

#[test]
fn worker_local_stream_lifetime_and_close_result() {
    let source = program(
        r#"let work be function() ret Outcome of Unit because CloseIssue requires [FileRead,State] =
  let stream be when call open stream(using: SourceAdapter { items: [1,2] })
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with CloseIssue.Failed
  when call next item(from: stream)
    is perfect with item then
      yield ()
    is imperfect with issue then
      yield ()
  return call close stream(stream: stream)
return when call run tasks(in: [work,work,work], maximum: 3, using: workers)
  is perfect with values then
    yield values is [perfect with (),perfect with (),perfect with ()]
  is imperfect with issue then
    yield false"#,
    );
    assert_eq!(
        Fixture::new(&source).both(&["--grant", "using=workers"], &[]),
        b"true\n"
    );
}
#[test]
fn structured_documents_and_returned_closures_cross_task_boundaries() {
    let prefix = "domain TaskExample\ntype Bundle has\n  markup of Html\n  and data of Json\n  and narrative of Text\n";
    let source=program(r#"let markup be html"""<p>Olá &amp; pronto.</p>"""
let data be json"""{"value":42}"""
let bundle be Bundle { markup: markup, data: data, narrative: text"Contexto" }
let work be function() ret Outcome of (Function () ret (String) requires []) because String =
  let prepared be function() ret String =
    return call concatenate(left: call render html(value: bundle.markup), right: call concatenate(left: call render json(value: bundle.data), right: call plain text(from: bundle.narrative)))
  return perfect with prepared
return when call run tasks(in: [work], maximum: 1, using: workers)
  is perfect with values then
    yield when values
      has first as head and rest as tail then
        yield when head
          is perfect with render then
            yield call render() is "<p>Olá &amp; pronto.</p>{\"value\":42}Contexto"
          is imperfect with issue then
            yield false
      is empty then
        yield false
  is imperfect with issue then
    yield false"#).replacen("domain TaskExample\n",prefix,1);
    assert_eq!(
        Fixture::new(&source).both(&["--grant", "using=workers"], &[]),
        b"true\n"
    );
}
#[test]
fn empty_and_denied_batches_have_no_worker_side_effects() {
    let source = program(
        r#"let jobs as List of (Function () ret (Outcome of Int because String) requires []) be []
let empty be call run tasks(in: jobs, maximum: 1, using: workers)
let denied be call run tasks(in: jobs, maximum: 5, using: workers)
let empty_ok be when empty
  is perfect with values then
    yield call size(of: values) is 0
  is imperfect with issue then
    yield false
return when denied
  is imperfect with issue then
    yield empty_ok and issue is TaskIssue.AdmissionDenied
  is perfect with values then
    yield false"#,
    );
    assert_eq!(
        Fixture::new(&source).both(&["--grant", "using=workers"], &[]),
        b"true\n"
    );
}
#[test]
fn repeated_batches_keep_worker_local_cell_quota_available() {
    let source = format!(
        r#"domain TaskExample
def main(using workers of TaskAuthority, state state of State) ret Bool requires [{EFFECTS}] =
  let work be function() ret Outcome of Int because String requires [State] =
    let cell be call new cell(value: 42, using: state)
    return perfect with call read cell(from: cell)
  return repeat with state be 0
    when state
      is 64 then
        finish with true
      otherwise
        when call run tasks(in: [work,work], maximum: 2, using: workers)
          is perfect with values then
            next with state + 1
          is imperfect with issue then
            finish with false
"#
    );
    assert_eq!(
        Fixture::new(&source).both(&["--grant", "using=workers", "--grant", "state=state"], &[]),
        b"true\n"
    );
}
#[test]
fn native_stack_budget_becomes_an_indexed_interruption() {
    let mut body = String::from("let work be function() ret Outcome of Int because String =\n");
    for i in 0..3500 {
        body.push_str(&format!("  let value{i} be {i}\n"));
    }
    body.push_str("  return perfect with value3499\nreturn when call run tasks(in: [work], maximum: 1, using: workers)\n  is imperfect with issue then\n    yield when issue\n      is TaskIssue.HostInterruption with partial then\n        yield call size(of: partial.progress.interrupted) is 1\n      otherwise\n        yield false\n  is perfect with values then\n    yield false");
    let fixture = Fixture::new(&program(&body));
    let output = fixture.command(
        "run",
        &["--grant", "using=workers"],
        &[("RAVA_MAX_TASK_STACK_BYTES", "1048576")],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"true\n");
    task_evidence::record(&program(&body), "native", &output.stdout);
}

#[test]
fn decoded_audio_crosses_workers_with_original_byte_identity() {
    let source = format!(
        r#"domain TaskExample
def main(using workers of TaskAuthority, input reader of FileRead) ret Bool requires [{EFFECTS}] =
  let location be when call path(value:"tone.wav")
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  let bytes be when call read file(from:location,using:reader)
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  let audio be when call decode audio(from:bytes)
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  let work be function() ret Outcome of AudioInfo because String =
    return perfect with call audio info(from:audio)
  return when call run tasks(in:[work,work],maximum:2,using:workers)
    is perfect with values then
      yield values is [perfect with call audio info(from:audio),perfect with call audio info(from:audio)]
    is imperfect with issue then
      yield false
"#
    );
    let root = Fixture::new(&source);
    fs::create_dir(root.0.join("data")).unwrap();
    fs::write(
        root.0.join("data/tone.wav"),
        include_bytes!("../../rava-media/tests/fixtures/tone.wav"),
    )
    .unwrap();
    let path = root.0.join("rava.toml");
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("\n[grants.input]\nkind='file-read'\nroot='data'\nmaximum_bytes=100000\n");
    fs::write(path, text).unwrap();
    assert_eq!(
        root.both(&["--grant", "using=workers", "--grant", "input=input"], &[]),
        b"true\n"
    );
}

#[test]
fn compiled_patterns_and_replacements_survive_task_snapshots() {
    let source = program(
        r#"when call Patterns.compile pattern(from: "(?<letter>é)")
  is imperfect with reason then
    return false
  is perfect with pattern then
    when call Patterns.replacement(for: pattern, template: "[$${letter}]")
      is imperfect with reason then
        return false
      is perfect with rewrite then
        let work be function() ret Outcome of Patterns.Replacement because String =
          return when (call Patterns.replace all matches(in: "éé", using: rewrite)) == "[é][é]"
            is true then
              yield perfect with rewrite
            is false then
              yield imperfect with "worker result"
        return when call run tasks(in: [work,work], maximum: 2, using: workers)
          is imperfect with issue then
            yield false
          is perfect with values then
            yield values == [perfect with rewrite, perfect with rewrite]"#,
    )
    .replacen(
        "domain TaskExample\n",
        "domain TaskExample\nimport Rava.Pattern as Patterns\n",
        1,
    );
    let f = Fixture::new(&source);
    let manifest = f.0.join("rava.toml");
    fs::write(
        &manifest,
        format!(
            "{}\n[standard]\nmodules=[\"Rava.Pattern\"]\n",
            fs::read_to_string(&manifest).unwrap()
        ),
    )
    .unwrap();
    let standard = f.0.join("standard");
    rava_stdlib::write_payload(&standard).unwrap();
    assert_eq!(
        f.both(
            &["--grant", "using=workers"],
            &[("RAVA_STANDARD_LIBRARY", standard.to_str().unwrap())]
        ),
        b"true\n"
    );
}

#[test]
fn url_header_and_cookie_values_survive_task_snapshots() {
    let source=program(r#"when call Urls.parse url(from: "https://example.com/a")
  is imperfect with issue then
    return false
  is perfect with url then
    when call Http.header name(from: "Content-Type")
      is imperfect with issue then
        return false
      is perfect with name then
        when call Http.header value(from: "text/plain")
          is imperfect with issue then
            return false
          is perfect with value then
            when call Http.cookie(name: "session", value: "abc")
              is imperfect with issue then
                return false
              is perfect with cookie then
                let bundle be ProtocolBundle { link: url, header: Http.Header { name: name, value: value }, cookie: cookie }
                let work be function() ret Outcome of ProtocolBundle because String =
                  return when (call Urls.render url(value: bundle's link)) == "https://example.com/a" and (call Http.header name text(value: bundle's header's name)) == "content-type" and (call Http.header value text(value: bundle's header's value)) == "text/plain" and (call Http.cookie value(of: bundle's cookie)) == "abc"
                    is true then
                      yield perfect with bundle
                    is false then
                      yield imperfect with "worker result"
                return when call run tasks(in: [work,work], maximum: 2, using: workers)
                  is imperfect with issue then
                    yield false
                  is perfect with values then
                    yield values == [perfect with bundle,perfect with bundle]"#).replacen("domain TaskExample\n","domain TaskExample\nimport Rava.Url as Urls\nimport Rava.Http as Http\ntype ProtocolBundle has\n  link of Urls.Url\n  and header of Http.Header\n  and cookie of Http.Cookie\n",1);
    let f = Fixture::new(&source);
    let manifest = f.0.join("rava.toml");
    fs::write(
        &manifest,
        format!(
            "{}\n[standard]\nmodules=[\"Rava.Url\",\"Rava.Http\"]\n",
            fs::read_to_string(&manifest).unwrap()
        ),
    )
    .unwrap();
    let standard = f.0.join("standard");
    rava_stdlib::write_payload(&standard).unwrap();
    assert_eq!(
        f.both(
            &["--grant", "using=workers"],
            &[("RAVA_STANDARD_LIBRARY", standard.to_str().unwrap())]
        ),
        b"true\n"
    );
}
