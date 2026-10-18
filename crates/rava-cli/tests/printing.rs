//! Console printing: `print`, `print line`, `print error` and `print error line` write exact
//! text, need only Console, close their writer on every outcome and report the first failing
//! stage with the whole output's progress; `render strings` and `render issue` format the
//! values a program most often prints.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use rava_host::{Host, IOWorkPolicy, Kind, Persistence, Request, console::TerminalInfo};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

/// Names a print outcome as `stage reason accepted uncertain cleanup`.
const DESCRIBE: &str = "
def issue name(issue of Terminal.ConsoleIssue) ret String =
  return when issue
    is Terminal.ConsoleIssue.Denied then
      yield \"Denied\"
    is Terminal.ConsoleIssue.Busy then
      yield \"Busy\"
    is Terminal.ConsoleIssue.BrokenPipe then
      yield \"BrokenPipe\"
    is Terminal.ConsoleIssue.TooLarge then
      yield \"TooLarge\"
    is anything then
      yield \"Other\"

def stop name(stop of IO.IOStop of (Terminal.ConsoleIssue)) ret String =
  return when stop
    is IO.IOStop.Domain with issue then
      yield call issue name(issue: issue)
    is IO.IOStop.Denied then
      yield \"StopDenied\"
    is anything then
      yield \"Stop\"

def number(value of Nat) ret String =
  return call Strings.render natural(value: value, base: Strings.NumberBase.Decimal)

def describe(result of Outcome of Unit because Terminal.PrintFailure) ret String =
  return when result
    is perfect with _ then
      yield \"ok\"
    is imperfect with failure then
      let stage be when failure.reason
        is Terminal.PrintStop.Acquire with issue then
          yield call concatenate(left: \"Acquire \", right: call issue name(issue: issue))
        is Terminal.PrintStop.Write with stop then
          yield call concatenate(left: \"Write \", right: call stop name(stop: stop))
        is Terminal.PrintStop.Flush with flush then
          yield call concatenate(left: \"Flush \", right: call stop name(stop: flush.reason))
        is Terminal.PrintStop.Close with (receipt, close) then
          yield call concatenate(left: \"Close \", right: call issue name(issue: close.reason))
      let cleanup be when failure.cleanup
        is absent then
          yield \"none\"
        is present with close then
          yield call issue name(issue: close.reason)
      yield call Strings.join strings(in: [stage, call number(value: failure.progress.accepted), call number(value: failure.progress.uncertain), cleanup], separator: \" \")
";

fn program(body: &str) -> String {
    format!(
        "domain Printing\nimport Rava.Console as Terminal\nimport Rava.IO as IO\nimport Rava.String as Strings\nimport Rava.Arguments as Args\n{DESCRIBE}\n{body}"
    )
}

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-printing-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self { root, bundle }
    }
    fn write(&self, name: &str, text: &str) {
        fs::write(self.root.join(name), text).unwrap();
    }
    /// A launch policy whose console grant has these actions and write total.
    fn policy(&self, name: &str, actions: &str, maximum: Option<u64>) {
        let limits = maximum.map_or(String::new(), |n| {
            format!("limits = {{ maximum_write_bytes = {n} }}\n")
        });
        self.write(
            name,
            &format!(
                "schema = 2\nprofile = \"local-v1\"\n[bindings]\nusing = \"terminal\"\n[grants.terminal]\nkind = \"console\"\nactions = {actions}\n{limits}"
            ),
        );
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.root)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle)
            .args(args);
        command
    }
    fn rava(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn the_four_functions_write_exact_text_to_their_channels_on_both_engines() {
    let fixture = Fixture::new();
    fixture.write(
        "exact.rava",
        &program(
            "
def show(using console of Console) ret Outcome of Unit because Terminal.PrintFailure requires [Console] =
  perform (call Terminal.print(value: \"a\", using: console))?
  perform (call Terminal.print line(value: \"\", using: console))?
  perform (call Terminal.print line(value: \"b\\n\", using: console))?
  perform (call Terminal.print(value: \"\", using: console))?
  perform (call Terminal.print(value: \"\\u{e9}\\u{1b}[1m\\nz\\u{202e}\", using: console))?
  perform (call Terminal.print error(value: \"e\", using: console))?
  return call Terminal.print error line(value: \"f\", using: console)

def main(using console of Console) ret Terminal.ExitStatus requires [Console] =
  return when call show(using: console)
    is perfect with _ then
      yield call Terminal.success()
    is imperfect with _ then
      yield call Terminal.failure()
",
        ),
    );
    fixture.policy("write.toml", "[\"write\"]", None);
    for action in ["reference", "run"] {
        let output = fixture.rava(&[action, "exact.rava", "--grants", "write.toml"]);
        assert!(
            output.status.success(),
            "{action}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            "a\nb\n\n\u{e9}\u{1b}[1m\nz\u{202e}".as_bytes(),
            "{action}"
        );
        assert_eq!(output.stderr, b"ef\n", "{action}");
    }
}

#[test]
fn the_line_feed_counts_against_the_write_total_and_stops_after_the_text() {
    let fixture = Fixture::new();
    fixture.write(
        "total.rava",
        &program(
            "
def main(using console of Console) ret String requires [Console] =
  let first be call describe(result: call Terminal.print line(value: \"hello\", using: console))
  let second be call describe(result: call Terminal.print line(value: \"x\", using: console))
  return call Strings.join strings(in: [first, second], separator: \"; \")
",
        ),
    );
    // Six bytes hold the text and its LF; five hold only the text.
    for (maximum, report) in [
        (6, "ok; Write TooLarge 0 0 none"),
        (5, "Write TooLarge 5 0 none; Write TooLarge 0 0 none"),
    ] {
        fixture.policy("total.toml", "[\"write\"]", Some(maximum));
        for action in ["reference", "run"] {
            let output = fixture.rava(&[action, "total.rava", "--grants", "total.toml"]);
            assert!(
                output.status.success(),
                "{action}: {}",
                text(&output.stderr)
            );
            let printed = if maximum == 6 { "hello\n" } else { "hello" };
            assert_eq!(
                text(&output.stdout),
                format!("{printed}{report}\n"),
                "{action}"
            );
        }
    }
}

#[test]
fn a_held_channel_gives_busy_and_every_print_releases_its_writer() {
    let fixture = Fixture::new();
    fixture.write(
        "busy.rava",
        &program(
            "
def main(using console of Console) ret String requires [Console] =
  let held be when call Terminal.standard output(using: console)
    is perfect with writer then
      let busy be call describe(result: call Terminal.print line(value: \"x\", using: console))
      let closed be when call Terminal.close console writer(writer: writer)
        is perfect with _ then
          yield \"closed\"
        is imperfect with _ then
          yield \"close failed\"
      yield call concatenate(left: busy, right: call concatenate(left: \", \", right: closed))
    is imperfect with _ then
      yield \"no writer\"
  let first be call describe(result: call Terminal.print line(value: \"y\", using: console))
  let again be call describe(result: call Terminal.print line(value: \"z\", using: console))
  return call Strings.join strings(in: [held, first, again], separator: \"; \")
",
        ),
    );
    fixture.policy("write.toml", "[\"write\"]", None);
    for action in ["reference", "run"] {
        let output = fixture.rava(&[action, "busy.rava", "--grants", "write.toml"]);
        assert!(
            output.status.success(),
            "{action}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            text(&output.stdout),
            "y\nz\nAcquire Busy 0 0 none, closed; ok; ok\n",
            "{action}"
        );
    }
}

#[test]
fn a_grant_without_write_is_refused_before_any_byte() {
    let fixture = Fixture::new();
    fixture.write(
        "denied.rava",
        &program(
            "
def main(using console of Console) ret String requires [Console] =
  return call describe(result: call Terminal.print line(value: \"secret\", using: console))
",
        ),
    );
    fixture.policy("read.toml", "[\"read\"]", None);
    for action in ["reference", "run"] {
        let output = fixture.rava(&[action, "denied.rava", "--grants", "read.toml"]);
        assert!(
            output.status.success(),
            "{action}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            text(&output.stdout),
            "Acquire Denied 0 0 none\n",
            "{action}"
        );
    }
}

#[test]
fn a_closed_pipe_stops_the_write_and_the_report_still_reaches_standard_error() {
    let fixture = Fixture::new();
    fixture.write(
        "pipe.rava",
        &program(
            "
def main(using console of Console) ret Terminal.ExitStatus requires [Console] =
  let report be call describe(result: call Terminal.print line(value: \"lost\", using: console))
  return when call Terminal.print error line(value: report, using: console)
    is perfect with _ then
      yield call Terminal.success()
    is imperfect with _ then
      yield call Terminal.failure()
",
        ),
    );
    fixture.policy("write.toml", "[\"write\"]", None);
    for action in ["reference", "run"] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let output = fixture
            .command(&[action, "pipe.rava", "--grants", "write.toml"])
            .stdout(Stdio::from(writer))
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{action}: {}",
            text(&output.stderr)
        );
        assert!(
            text(&output.stderr).ends_with("Write BrokenPipe 0 0 none\n"),
            "{action}: {}",
            text(&output.stderr)
        );
    }
}

#[test]
fn flush_and_close_failures_keep_the_first_stage_and_the_cleanup() {
    let f = strings::Fixture::new();
    let source = program(
        "
def main(using console of Console) ret String requires [Console] =
  return call describe(result: call Terminal.print line(value: \"ab\", using: console))
",
    );
    let p = f.program(&source);
    for (flush, close, report) in [
        (true, false, "Flush Other 3 0 none\n"),
        (true, true, "Flush Other 3 0 Other\n"),
        (false, true, "Close Other 3 0 none\n"),
        (false, false, "ok\n"),
    ] {
        let mut h = Host::memory();
        let console = h
            .install_console_memory(Vec::new(), [TerminalInfo::default(); 3])
            .unwrap();
        h.install_io_work(IOWorkPolicy::release(rava_host::RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        let g = h
            .grant(Request {
                name: "terminal".into(),
                kind: Kind::Console,
                root: None,
                maximum: 64,
                persistence: Persistence::Written,
                provider: None,
                file_policy: None,
            })
            .unwrap();
        console.fail_flushes(flush);
        console.fail_closes(close);
        let result = rava_reference::execute_with_host(&p, Default::default(), h, vec![g]).unwrap();
        assert_eq!(result.output, report, "flush {flush}, close {close}");
        // The text and LF were accepted before the flush, and are not written again.
        assert_eq!(
            console.output(rava_host::console::Channel::Output),
            b"ab\n",
            "flush {flush}, close {close}"
        );
    }
}

#[test]
fn printing_needs_only_console_and_a_pure_caller_is_refused() {
    let fixture = Fixture::new();
    fixture.write(
        "pure.rava",
        &program(
            "
def quiet(using console of Console) ret Outcome of Unit because Terminal.PrintFailure =
  return call Terminal.print line(value: \"x\", using: console)

def main() ret Bool =
  return true
",
        ),
    );
    let output = fixture.rava(&["check", "pure.rava"]);
    assert!(!output.status.success(), "{}", text(&output.stdout));
    assert!(
        text(&output.stderr).contains("Console"),
        "{}",
        text(&output.stderr)
    );
    fixture.write(
        "console.rava",
        &program(
            "
def loud(using console of Console) ret Outcome of Unit because Terminal.PrintFailure requires [Console] =
  return call Terminal.print line(value: \"x\", using: console)

def main() ret Bool =
  return true
",
        ),
    );
    let output = fixture.rava(&["check", "console.rava"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
}

#[test]
fn arguments_print_as_a_readable_list_and_an_issue_by_its_name() {
    let fixture = Fixture::new();
    fixture.write(
        "arguments.rava",
        &program(
            "
def report(supplied of Args.Arguments, using console of Console) ret Outcome of Unit because Terminal.PrintFailure requires [Console] =
  return when call Args.argument strings(from: supplied)
    is perfect with values then
      yield call Terminal.print line(value: call Strings.render strings(in: values), using: console)
    is imperfect with reason then
      yield call Terminal.print error line(value: call Args.render issue(value: reason), using: console)

def main(supplied of Args.Arguments, using console of Console) ret Terminal.ExitStatus requires [Console] =
  return when call report(supplied: supplied, using: console)
    is perfect with _ then
      yield call Terminal.success()
    is imperfect with _ then
      yield call Terminal.failure()
",
        ),
    );
    fixture.policy("write.toml", "[\"write\"]", None);
    for action in ["reference", "run"] {
        let output = fixture.rava(&[
            action,
            "arguments.rava",
            "--grants",
            "write.toml",
            "--",
            "hello",
            "two words",
            "",
            "say \"hi\"",
        ]);
        assert!(
            output.status.success(),
            "{action}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            text(&output.stdout),
            "[\"hello\", \"two words\", \"\", \"say \\\"hi\\\"\"]\n",
            "{action}"
        );
        let mut command =
            fixture.command(&[action, "arguments.rava", "--grants", "write.toml", "--"]);
        {
            use std::os::unix::ffi::OsStrExt;
            command.arg("ok").arg(std::ffi::OsStr::from_bytes(b"\xff"));
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{action}: {}",
            text(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "{action}");
        assert!(
            text(&output.stderr).ends_with("InvalidEncoding(index(1))\n"),
            "{action}: {}",
            text(&output.stderr)
        );
    }
    // Every issue has its exact name.
    fixture.write(
        "issues.rava",
        &program(
            "
def main() ret String =
  return call Strings.join strings(in: [
    call Args.render issue(value: Args.ArgumentIssue.TooMany),
    call Args.render issue(value: Args.ArgumentIssue.TooLarge),
    call Args.render issue(value: Args.ArgumentIssue.ContainsNul with call index(value: 0)),
    call Args.render issue(value: Args.ArgumentIssue.InvalidEncoding with call index(value: 4096))
  ], separator: \" \")
",
        ),
    );
    for action in ["reference", "run"] {
        let output = fixture.rava(&[action, "issues.rava"]);
        assert!(
            output.status.success(),
            "{action}: {}",
            text(&output.stderr)
        );
        assert_eq!(
            text(&output.stdout),
            "TooMany TooLarge ContainsNul(index(0)) InvalidEncoding(index(4096))\n",
            "{action}"
        );
    }
}

#[test]
fn a_rendered_list_is_checked_against_the_string_limit_at_its_exact_size() {
    let fixture = Fixture::new();
    // `\u{1}` shows as five bytes, so 209,714 of them, a two-byte tail and the brackets and
    // quotes come to exactly 1,048,576 bytes, the String limit; a three-byte tail is one over.
    for (tail, fits) in [("ab", true), ("abc", false)] {
        fixture.write(
            "limit.rava",
            &format!(
                "import Rava.String as Strings\n\ndef main() ret Nat =\n  let element be call concatenate(left: call Strings.repeat string(value: \"\\u{{1}}\", times: 209714), right: \"{tail}\")\n  return call Strings.utf8 byte count(of: call Strings.render strings(in: [element]))\n"
            ),
        );
        for action in ["reference", "run"] {
            let output = fixture.rava(&[action, "limit.rava"]);
            if fits {
                assert!(
                    output.status.success(),
                    "{action}: {}",
                    text(&output.stderr)
                );
                assert_eq!(text(&output.stdout), "1048576\n", "{action}");
            } else {
                assert!(!output.status.success(), "{action}");
                assert!(
                    output.stdout.is_empty(),
                    "{action}: {}",
                    text(&output.stdout)
                );
                assert!(
                    text(&output.stderr).contains("String bytes"),
                    "{action}: {}",
                    text(&output.stderr)
                );
            }
        }
    }
}
