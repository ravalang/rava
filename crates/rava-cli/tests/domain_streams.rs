//! Console and file stream operations that need only their own effect: a program that prints
//! declares Console, and one that copies a file declares FileRead and FileWrite, never Network.
#![cfg(unix)]
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const PRINT: &str = "domain Print
import Rava.Console as Terminal
import Rava.IO as IO

def main(using console of Console) ret Terminal.ExitStatus requires [Console] =
  return when call Terminal.standard output(using: console)
    is perfect with writer then
      let wrote be when call Terminal.write to console(content: call encode utf8(from: \"hello\\n\"), to: writer, wait: IO.Wait.Unbounded)
        is perfect with _ then
          yield true
        is anything then
          yield false
      let flushed be when call Terminal.flush console writer(writer: writer, wait: IO.Wait.Unbounded)
        is perfect with receipt then
          yield receipt.accepted == 6
        is anything then
          yield false
      let closed be when call Terminal.close console writer(writer: writer)
        is perfect with _ then
          yield true
        is anything then
          yield false
      yield when wrote and flushed and closed
        is true then
          yield call Terminal.success()
        is false then
          yield call Terminal.failure()
    is anything then
      yield call Terminal.failure()
";

const COPY: &str = "domain Copy
import Rava.Files as Files
import Rava.IO as IO

def copied(from reader of IO.Reader of (FileReadIssue, CloseIssue), to writer of IO.Writer of (FileWriteIssue, WriteReceipt, CloseIssue)) ret Bool requires [FileRead, FileWrite] =
  return when call Files.read from file(from: reader, maximum: 1024, wait: IO.Wait.Unbounded)
    is perfect with chunk then
      yield when chunk
        is present with content then
          yield when call Files.write to file(content: content, to: writer, wait: IO.Wait.Unbounded)
            is perfect with _ then
              yield true
            is anything then
              yield false
        is absent then
          yield true
    is anything then
      yield false

def main(input of FileRead, output of FileWrite) ret String requires [FileRead, FileWrite] =
  let source be when call path(value: \"in.txt\")
    is perfect with value then
      yield value
    is imperfect with _ then
      return \"bad path\"
  let target be when call path(value: \"out.txt\")
    is perfect with value then
      yield value
    is imperfect with _ then
      return \"bad path\"
  return when call Files.open file reader(from: source, using: input)
    is perfect with reader then
      yield when call Files.open file writer(to: target, using: output)
        is perfect with writer then
          let ok be call copied(from: reader, to: writer)
          let flushed be when call Files.flush file writer(writer: writer, wait: IO.Wait.Unbounded)
            is perfect with _ then
              yield true
            is anything then
              yield false
          let closed be when call Files.close file writer(writer: writer)
            is perfect with _ then
              yield true
            is anything then
              yield false
          let read be when call Files.close file reader(reader: reader)
            is perfect with _ then
              yield true
            is anything then
              yield false
          yield when ok and flushed and closed and read
            is true then
              yield \"copied\"
            is false then
              yield \"failed\"
        is anything then
          let read be when call Files.close file reader(reader: reader)
            is anything then
              yield ()
          yield \"no writer\"
    is anything then
      yield \"no reader\"
";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-domain-streams-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("print.rava"), PRINT).unwrap();
        fs::write(root.join("copy.rava"), COPY).unwrap();
        fs::write(root.join("in.txt"), "streamed").unwrap();
        fs::write(
            root.join("console.toml"),
            "schema = 2\nprofile = \"local-v1\"\n[bindings]\nusing = \"terminal\"\n[grants.terminal]\nkind = \"console\"\nactions = [\"write\"]\n",
        )
        .unwrap();
        Self { root, bundle }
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
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn text(output: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn a_program_that_prints_needs_only_console_in_both_engines() {
    let fixture = Fixture::new();
    for action in ["reference", "run"] {
        let output = fixture.rava(&[action, "print.rava", "--grants", "console.toml"]);
        let (stdout, stderr) = text(&output);
        assert!(output.status.success(), "{action}: {stderr}");
        assert_eq!(stdout, "hello\n", "{action}");
    }
}

#[test]
fn a_file_copy_needs_only_file_read_and_write_in_both_engines() {
    let fixture = Fixture::new();
    for action in ["reference", "run"] {
        let _ = fs::remove_file(fixture.root.join("out.txt"));
        let output = fixture.rava(&[
            action,
            "copy.rava",
            "--read",
            "input=in.txt",
            "--write",
            "output=out.txt",
        ]);
        let (stdout, stderr) = text(&output);
        assert!(output.status.success(), "{action}: {stderr}");
        assert_eq!(stdout.trim(), "copied", "{action}");
        assert_eq!(
            fs::read_to_string(fixture.root.join("out.txt")).unwrap(),
            "streamed",
            "{action}"
        );
    }
}

#[test]
fn generic_io_keeps_its_ceiling_and_a_console_operation_refuses_a_file_writer() {
    let fixture = Fixture::new();
    // IO's write bytes serves every stream, so a Console-only function cannot call it.
    fs::write(
        fixture.root.join("generic.rava"),
        PRINT.replace("Terminal.write to console(", "IO.write bytes("),
    )
    .unwrap();
    let output = fixture.rava(&["check", "generic.rava"]);
    assert!(!output.status.success());
    assert!(text(&output).1.contains("Network"), "{}", text(&output).1);
    // A console operation takes only a console writer.
    fs::write(
        fixture.root.join("mixed.rava"),
        COPY.replace("Files.write to file(", "Terminal.write to console(")
            .replace(
                "import Rava.Files as Files",
                "import Rava.Files as Files\nimport Rava.Console as Terminal",
            ),
    )
    .unwrap();
    let output = fixture.rava(&["check", "mixed.rava"]);
    assert!(!output.status.success(), "{}", text(&output).0);
}
