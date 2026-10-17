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

const MANIFEST: &str = "[project]\nname = \"copy\"\nlanguage = \"0.0.3\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[grants]\n\n[modules]\n\"Copy\" = \"copy.rava\"\n";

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

#[test]
fn inspect_reads_the_same_description_from_source_and_executable() {
    let fixture = Fixture::new();
    let program = fixture.root.join("copy");
    assert!(
        fixture
            .rava(&["build", "copy.rava", "-o", program.to_str().unwrap()])
            .status
            .success()
    );
    let source = fixture.rava(&["inspect", "--permissions", "copy.rava", "--json"]);
    let built = fixture.rava(&[
        "inspect",
        "--permissions",
        "--executable",
        program.to_str().unwrap(),
        "--json",
    ]);
    let package = fixture.rava(&[
        "inspect",
        "--permissions",
        "--manifest",
        "rava.toml",
        "--json",
    ]);
    assert!(source.status.success(), "{}", stderr(&source));
    assert_eq!(stdout(&source), stdout(&built));
    assert_eq!(stdout(&source), stdout(&package));
    let description: serde_json::Value = serde_json::from_str(&stdout(&source)).unwrap();
    assert_eq!(description["grants"][0]["label"], "input");
    assert_eq!(description["grants"][1]["kind"], "file-write");
    let text = fixture.rava(&["inspect", "--permissions", "copy.rava"]);
    assert!(stdout(&text).contains("input: file-read (FileRead), required"));
}

#[test]
fn inspect_never_runs_the_program_and_refuses_other_files() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("loud.rava"),
        "def main() ret String =\n  return \"RAN\"\n",
    )
    .unwrap();
    let program = fixture.root.join("loud");
    assert!(
        fixture
            .rava(&["build", "loud.rava", "-o", program.to_str().unwrap()])
            .status
            .success()
    );
    let output = fixture.rava(&[
        "inspect",
        "--permissions",
        "--executable",
        program.to_str().unwrap(),
    ]);
    assert!(
        output.status.success() && !stdout(&output).contains("RAN"),
        "{}",
        stdout(&output)
    );
    assert!(stdout(&output).contains("needs no grants"));
    fs::write(fixture.root.join("script.sh"), "#!/bin/sh\necho RAN\n").unwrap();
    let output = fixture.rava(&["inspect", "--permissions", "--executable", "script.sh"]);
    assert!(!output.status.success() && !stdout(&output).contains("RAN"));
    assert!(
        stderr(&output).contains("not a 64-bit Mach-O or ELF"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn plan_states_each_grant_and_fails_when_one_is_missing() {
    let fixture = Fixture::new();
    let output = fixture.rava(&[
        "plan",
        "copy.rava",
        "--read",
        "input=in.txt",
        "--write",
        "output=.",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("Profile local-v1"));
    assert!(text.contains(&format!("{}/in.txt (file)", fixture.root.display())));
    assert!(text.contains("broad     the whole folder tree"));
    let json = fixture.rava(&[
        "plan",
        "copy.rava",
        "--read",
        "input=in.txt",
        "--write",
        "output=out.txt",
        "--json",
    ]);
    let value: serde_json::Value = serde_json::from_str(&stdout(&json)).unwrap();
    assert_eq!(value["plan"]["entries"][1]["scope"], "file");
    assert_eq!(
        value["plan"]["entries"][0]["limits"][0]["value"],
        "no_total"
    );
    let missing = fixture.rava(&["plan", "copy.rava", "--read", "input=in.txt"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(stderr(&missing).contains("`output:`"));
    // Planning opens no data and writes nothing.
    assert_eq!(fixture.output(), None);
}

#[test]
fn launch_resolves_the_policy_and_forwards_the_program_arguments() {
    let fixture = Fixture::new();
    let program = fixture.root.join("copy");
    assert!(
        fixture
            .rava(&["build", "copy.rava", "-o", program.to_str().unwrap()])
            .status
            .success()
    );
    fs::create_dir(fixture.root.join("policies")).unwrap();
    fs::write(
        fixture.root.join("policies/copy.toml"),
        "schema = 2\nprofile = \"local-v1\"\n[bindings]\ninput = \"source\"\noutput = \"target\"\n\
         [grants.source]\nkind = \"file-read\"\nroot = \"../in.txt\"\nactions = [\"read\"]\n\
         [grants.target]\nkind = \"file-write\"\nroot = \"../out.txt\"\nactions = [\"create\"]\n",
    )
    .unwrap();
    // The descriptor carries absolute roots, so the policy's folder no longer matters.
    copied(&fixture.rava(&[
        "launch",
        program.to_str().unwrap(),
        "--grants",
        "policies/copy.toml",
    ]));
    assert_eq!(fixture.output().as_deref(), Some("hello"));
    let refused = fixture.rava(&["launch", "script.sh"]);
    assert!(!refused.status.success());

    fs::write(
        fixture.root.join("echo.rava"),
        "import Rava.Arguments as Args\nalias Input to Args.Arguments\ndef main(received of Input) ret List of String =\n  return when call Args.argument strings(from: received)\n    is perfect with values then\n      yield values\n    is imperfect with issue then\n      yield []\n",
    )
    .unwrap();
    let echo = fixture.root.join("echo");
    assert!(
        fixture
            .rava(&["build", "echo.rava", "-o", echo.to_str().unwrap()])
            .status
            .success()
    );
    let output = fixture.rava(&[
        "launch",
        echo.to_str().unwrap(),
        "--",
        "one",
        "--read",
        "two",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("\"one\", \"--read\", \"two\""),
        "{}",
        stdout(&output)
    );
}

#[test]
fn grant_purposes_come_from_the_entry_documentation() {
    let fixture = Fixture::new();
    let documented = format!(
        "## @rava 1\n## Copies one file.\n## @grant input The file to copy.\n## @grant output Where the copy goes.\n{}",
        COPY.trim_start_matches("domain Copy\n\n")
    );
    fs::write(
        fixture.root.join("copy.rava"),
        format!("domain Copy\n\n{documented}"),
    )
    .unwrap();
    let program = fixture.root.join("copy");
    assert!(
        fixture
            .rava(&["build", "copy.rava", "-o", program.to_str().unwrap()])
            .status
            .success()
    );
    let source = fixture.rava(&["inspect", "--permissions", "copy.rava", "--json"]);
    let built = fixture.rava(&[
        "inspect",
        "--permissions",
        "--executable",
        program.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(stdout(&source), stdout(&built));
    let value: serde_json::Value = serde_json::from_str(&stdout(&source)).unwrap();
    assert_eq!(value["grants"][0]["purpose"], "The file to copy.");
    assert_eq!(value["grants"][1]["purpose"], "Where the copy goes.");
    let text = fixture.rava(&["inspect", "--permissions", "copy.rava"]);
    assert!(stdout(&text).contains("purpose    The file to copy."));
    assert!(fixture.rava(&["check", "copy.rava"]).status.success());

    for (change, message) in [
        ("@grant input The file", "names no grant argument"),
        ("@grant output Where", "one @grant line"),
        ("@grant input", "a purpose of at most"),
    ] {
        let broken = match change {
            "@grant input The file" => {
                documented.replace("@grant input The file", "@grant inptu The file")
            }
            "@grant output Where" => {
                documented.replace("@grant output Where", "@grant input Where")
            }
            _ => documented.replace("@grant input The file to copy.", "@grant input"),
        };
        fs::write(
            fixture.root.join("copy.rava"),
            format!("domain Copy\n\n{broken}"),
        )
        .unwrap();
        for action in [
            &["check", "copy.rava"][..],
            &["build", "copy.rava", "-o", "broken"],
        ] {
            let output = fixture.rava(action);
            assert!(
                !output.status.success() && stderr(&output).contains(message),
                "{action:?}: {}",
                stderr(&output)
            );
        }
    }
}

#[test]
fn migrate_prints_a_policy_that_launches_the_same_grants() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.root.join("data")).unwrap();
    fs::write(fixture.root.join("data/in.txt"), "hello").unwrap();
    fs::write(
        fixture.root.join("rava.toml"),
        MANIFEST.replace(
            "[grants]\n",
            "[grants.source]\nkind = \"file-read\"\nroot = \"data\"\nmaximum_bytes = 64\n\n[grants.target]\nkind = \"file-write\"\nroot = \".\"\nmaximum_bytes = 64\npersistence = \"written\"\n",
        ),
    )
    .unwrap();
    let output = fixture.rava(&[
        "migrate",
        "--manifest",
        "rava.toml",
        "--grant",
        "input=source",
        "--grant",
        "output=target",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let policy = stdout(&output);
    assert!(policy.contains("# Changed meaning: Roots are absolute paths"));
    assert!(policy.contains("maximum_stream_bytes = 64"));
    fs::write(fixture.root.join("migrated.toml"), &policy).unwrap();
    let output = fixture.rava(&[
        "plan",
        "--manifest",
        "rava.toml",
        "--grants",
        "migrated.toml",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("maximum_buffered_read_bytes: 64 (policy)"));
    for action in ["run", "reference"] {
        fixture.reset();
        copied(&fixture.rava(&[
            action,
            "--manifest",
            "rava.toml",
            "--grants",
            "migrated.toml",
        ]));
        assert_eq!(fixture.output().as_deref(), Some("hello"), "{action}");
    }
    let json = fixture.rava(&[
        "migrate",
        "--manifest",
        "rava.toml",
        "--grant",
        "input=source",
        "--grant",
        "output=target",
        "--json",
    ]);
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(value["policy"], policy.as_str());
    assert_eq!(value["changes"].as_array().unwrap().len(), 1);
    // A missing selection fails as a legacy launch would.
    let output = fixture.rava(&[
        "migrate",
        "--manifest",
        "rava.toml",
        "--grant",
        "input=source",
    ]);
    assert!(!output.status.success());
}
