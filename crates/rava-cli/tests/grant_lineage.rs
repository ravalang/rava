//! Grant lineage through both engines: narrowed grants are reclaimed by value lifetime, and a grant
//! narrowed inside a task cannot leave it.
#![cfg(unix)]
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

const EFFECTS: &str = "FileRead, FileWrite, Network, Clock, Random, Console, State, Task";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-grant-lineage-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("main.rava"), source).unwrap();
        fs::write(
            root.join("rava.toml"),
            "[project]\nname = \"lineage\"\nlanguage = \"0.0.2\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[standard]\nmodules = [\"Rava.Files\"]\n\n[grants.workers]\nkind = \"task\"\nmaximum_tasks = 2\n\n[grants.input]\nkind = \"file-read\"\nroot = \"data\"\nmaximum_bytes = 4096\n\n[modules]\nLineage = \"main.rava\"\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("data/a")).unwrap();
        fs::write(root.join("data/a/file"), "inside").unwrap();
        Self { root, bundle }
    }
    fn rava(&self, action: &str) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.root)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle)
            .arg(action)
            .arg("--manifest")
            .arg(self.root.join("rava.toml"));
        if action != "check" {
            command.args(["--grant", "using=workers", "--grant", "input=input"]);
        }
        command.stdin(Stdio::null()).output().unwrap()
    }
    /// The program's output, which both engines must agree on.
    fn both(&self) -> String {
        let check = self.rava("check");
        assert!(
            check.status.success(),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
        let reference = self.rava("reference");
        assert!(
            reference.status.success(),
            "{}",
            String::from_utf8_lossy(&reference.stderr)
        );
        let native = self.rava("run");
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(reference.stdout, native.stdout);
        String::from_utf8(reference.stdout).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn program(body: &str) -> String {
    format!(
        "domain Lineage\nimport Rava.Files as Files\n\n{body}\ndef paths() ret Outcome of (Pair of RelativePath and RelativePath) because PathIssue =\n  let folder be call path(value: \"a\")?\n  let file be call path(value: \"file\")?\n  return perfect with (folder, file)\n"
    )
}

#[test]
fn narrowing_in_a_loop_reuses_registry_slots() {
    // Four times the registry's 256 live grants, each narrowing dropped before the next.
    let source = program(&format!(
        "def cycle(times of Int, folder of RelativePath, file of RelativePath, reads of FileRead) ret Bool requires [FileRead] =
  return when times
    is 0 then
      yield true
    otherwise
      let ok be when call Files.narrow file read(to: folder, from: reads)
        is perfect with narrowed then
          yield (call read file(from: file, using: narrowed)) == (perfect with call encode utf8(from: \"inside\"))
        is imperfect with issue then
          yield false
      yield when ok
        is true then
          yield call cycle(times: times minus 1, folder: folder, file: file, reads: reads)
        is false then
          yield false

def main(using workers of TaskAuthority, input reads of FileRead) ret Bool requires [{EFFECTS}] =
  return when call paths()
    is perfect with pair then
      yield call cycle(times: 1024, folder: pair.left, file: pair.right, reads: reads)
    is imperfect with issue then
      yield false
"
    ));
    assert_eq!(Fixture::new(&source).both(), "true\n");
}

#[test]
fn a_grant_narrowed_in_a_task_cannot_leave_it() {
    let source = program(&format!(
        "def main(using workers of TaskAuthority, input reads of FileRead) ret String requires [{EFFECTS}] =
  let folder be when call paths()
    is perfect with pair then
      yield pair.left
    is imperfect with issue then
      return \"paths\"
  let leak be function() ret Outcome of FileRead because String requires [FileRead] =
    return when call Files.narrow file read(to: folder, from: reads)
      is perfect with narrowed then
        yield perfect with narrowed
      is imperfect with issue then
        yield imperfect with \"narrow\"
  let use be function() ret Outcome of Bool because String requires [FileRead] =
    return when call Files.narrow file read(to: folder, from: reads)
      is perfect with narrowed then
        yield perfect with true
      is imperfect with issue then
        yield imperfect with \"narrow\"
  let used be when call run tasks(in: [use], maximum: 1, using: workers)
    is perfect with values then
      yield values is [perfect with true]
    is imperfect with issue then
      yield false
  return when call run tasks(in: [leak], maximum: 1, using: workers)
    is perfect with values then
      yield when used
        is true then
          yield \"returned\"
        is false then
          yield \"unused\"
    is imperfect with issue then
      yield when used
        is true then
          yield \"refused\"
        is false then
          yield \"unused\"
"
    ));
    assert_eq!(Fixture::new(&source).both(), "refused\n");
}
