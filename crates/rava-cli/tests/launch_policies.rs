//! Launch policies and the read and write flags, through `rava run`, `rava reference` and a
//! built program's own launch.
#![cfg(unix)]
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

const COPY: &str = "domain Copy

def main(input reader of FileRead, output writer of FileWrite) ret String requires [FileRead, FileWrite] =
  let source be when call path(value: \"in.txt\")
    is perfect with value then
      yield value
    is imperfect with reason then
      return \"bad path\"
  let target be when call path(value: \"out.txt\")
    is perfect with value then
      yield value
    is imperfect with reason then
      return \"bad path\"
  let bytes be when call read file(from: source, using: reader)
    is perfect with value then
      yield value
    is imperfect with reason then
      return \"read refused\"
  return when call save file(content: bytes, to: target, using: writer)
    is perfect with receipt then
      yield \"copied\"
    is imperfect with reason then
      yield \"write refused\"
";

const MANIFEST: &str = "[project]\nname = \"copy\"\nlanguage = \"0.0.1\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[grants]\n\n[modules]\n\"Copy\" = \"copy.rava\"\n";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-launch-policies-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("copy.rava"), COPY).unwrap();
        fs::write(root.join("rava.toml"), MANIFEST).unwrap();
        fs::write(root.join("in.txt"), "hello").unwrap();
        fs::write(root.join("other.txt"), "other").unwrap();
        Self { root, bundle }
    }
    fn command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.root)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle);
        command
    }
    fn rava(&self, args: &[&str]) -> Output {
        self.command(Path::new(env!("CARGO_BIN_EXE_rava")))
            .args(args)
            .output()
            .unwrap()
    }
    fn output(&self) -> Option<String> {
        fs::read_to_string(self.root.join("out.txt")).ok()
    }
    fn reset(&self) {
        let _ = fs::remove_file(self.root.join("out.txt"));
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
fn copied(output: &Output) {
    assert!(
        output.status.success() && stdout(output).contains("copied"),
        "stdout={} stderr={}",
        stdout(output),
        stderr(output)
    );
}

#[test]
fn flags_grant_one_file_each_in_both_engines() {
    let fixture = Fixture::new();
    for action in ["run", "reference"] {
        fixture.reset();
        let output = fixture.rava(&[
            action,
            "copy.rava",
            "--read",
            "input=in.txt",
            "--write",
            "output=out.txt",
        ]);
        copied(&output);
        assert_eq!(fixture.output().as_deref(), Some("hello"), "{action}");
        // The read grant names only other.txt, so in.txt is refused.
        fixture.reset();
        let output = fixture.rava(&[
            action,
            "copy.rava",
            "--read",
            "input=other.txt",
            "--write",
            "output=out.txt",
        ]);
        assert!(
            stdout(&output).contains("read refused"),
            "{action}: {}",
            stdout(&output)
        );
        // A folder grants its tree.
        let output = fixture.rava(&[
            action,
            "copy.rava",
            "--read",
            "input=.",
            "--write",
            "output=.",
        ]);
        copied(&output);
    }
}

#[test]
fn a_launch_policy_grants_a_package_and_a_single_file() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("policy.toml"),
        "schema = 2\nprofile = \"local-v1\"\n\n[bindings]\ninput = \"source\"\noutput = \"target\"\n\n\
         [grants.source]\nkind = \"file-read\"\nroot = \"in.txt\"\nactions = [\"read\"]\n\n\
         [grants.target]\nkind = \"file-write\"\nroot = \".\"\nactions = [\"create\"]\nrecursive = false\n",
    )
    .unwrap();
    for args in [
        &["run", "--manifest", "rava.toml", "--grants", "policy.toml"][..],
        &[
            "reference",
            "--manifest",
            "rava.toml",
            "--grants",
            "policy.toml",
        ],
        &["run", "copy.rava", "--grants", "policy.toml"],
        &["reference", "copy.rava", "--grants", "policy.toml"],
    ] {
        fixture.reset();
        copied(&fixture.rava(args));
        assert_eq!(fixture.output().as_deref(), Some("hello"), "{args:?}");
    }
    // Without `replace`, an existing out.txt cannot be overwritten.
    let output = fixture.rava(&["run", "copy.rava", "--grants", "policy.toml"]);
    assert!(
        stdout(&output).contains("write refused"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn a_built_program_reads_a_policy_from_a_file_or_a_descriptor() {
    let fixture = Fixture::new();
    let program = fixture.root.join("copy");
    let built = fixture.rava(&["build", "copy.rava", "-o", program.to_str().unwrap()]);
    assert!(built.status.success(), "{}", stderr(&built));
    let relative = "schema = 2\nprofile = \"local-v1\"\n[bindings]\ninput = \"source\"\noutput = \"target\"\n\
                    [grants.source]\nkind = \"file-read\"\nroot = \"in.txt\"\nactions = [\"read\"]\n\
                    [grants.target]\nkind = \"file-write\"\nroot = \"out.txt\"\nactions = [\"create\"]\n";
    fs::write(fixture.root.join("policy.toml"), relative).unwrap();
    copied(
        &fixture
            .command(&program)
            .args(["--grants", "policy.toml"])
            .output()
            .unwrap(),
    );
    fixture.reset();
    copied(
        &fixture
            .command(&program)
            .args(["--read", "input=in.txt", "--write", "output=out.txt"])
            .output()
            .unwrap(),
    );
    let descriptor = |text: &str| {
        let mut child = fixture
            .command(&program)
            .args(["--grants-fd", "0"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    // A descriptor has no folder, so relative roots are refused.
    fixture.reset();
    let output = descriptor(relative);
    assert!(
        !output.status.success() && stderr(&output).contains("absolute"),
        "{}",
        stderr(&output)
    );
    let root = fixture.root.display().to_string();
    let absolute = relative
        .replace("root = \"in.txt\"", &format!("root = \"{root}/in.txt\""))
        .replace("root = \"out.txt\"", &format!("root = \"{root}/out.txt\""));
    copied(&descriptor(&absolute));
}

#[test]
fn legacy_and_policy_grants_do_not_mix() {
    let fixture = Fixture::new();
    let output = fixture.rava(&[
        "run",
        "--manifest",
        "rava.toml",
        "--grant",
        "input=x",
        "--read",
        "input=in.txt",
    ]);
    assert!(!output.status.success());
    let program = fixture.root.join("copy");
    assert!(
        fixture
            .rava(&["build", "copy.rava", "-o", program.to_str().unwrap()])
            .status
            .success()
    );
    let output = fixture
        .command(&program)
        .args(["--manifest", "rava.toml", "--read", "input=in.txt"])
        .output()
        .unwrap();
    assert!(
        !output.status.success() && stderr(&output).contains("one source of grants"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn unknown_and_missing_labels_are_refused_before_running() {
    let fixture = Fixture::new();
    for action in ["run", "reference"] {
        let output = fixture.rava(&[
            action,
            "copy.rava",
            "--read",
            "input=in.txt",
            "--write",
            "output=out.txt",
            "--read",
            "extra=in.txt",
        ]);
        assert!(
            !output.status.success() && stderr(&output).contains("extra"),
            "{}",
            stderr(&output)
        );
        let output = fixture.rava(&[action, "copy.rava", "--read", "input=in.txt"]);
        assert!(
            !output.status.success() && stderr(&output).contains("output"),
            "{}",
            stderr(&output)
        );
        assert_eq!(fixture.output(), None);
    }
}
