#![cfg(unix)]
use serde_json::Value;
use std::{
    ffi::OsString,
    fs,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-application-arguments-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("application.rava"), source).unwrap();
        Self { root, bundle }
    }
    fn command(&self, action: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .arg(action)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle);
        command
    }
    fn file(&self, action: &str) -> Command {
        let mut command = self.command(action);
        command.arg(self.root.join("application.rava"));
        command
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
#[test]
fn launcher_suffix_preserves_empty_duplicate_tool_flags_and_non_utf8_input() {
    let cases = [
        ("[]", Vec::<OsString>::new(), false),
        (
            "[\"\", \"--\", \"--help\", \"--json\", \"--grant\", \"--color=never\", \"same\", \"same\"]",
            [
                "",
                "--",
                "--help",
                "--json",
                "--grant",
                "--color=never",
                "same",
                "same",
            ]
            .into_iter()
            .map(OsString::from)
            .collect(),
            false,
        ),
        (
            "[]",
            vec![
                OsString::from("valid"),
                OsString::from_vec(vec![0xff, b'x']),
            ],
            true,
        ),
    ];
    for (expected, args, invalid) in cases {
        let source = format!(
            "import Rava.Arguments as Args\nalias Input to Args.Arguments\ndef main(received of Input) ret Bool =\n  return when call Args.argument strings(from: received)\n    is perfect with values then\n      yield {}\n    is imperfect with issue then\n      yield when issue\n        is Args.ArgumentIssue.InvalidEncoding with index then\n          yield {}\n        otherwise\n          yield false\n",
            if invalid {
                "false".into()
            } else {
                format!("values == {expected}")
            },
            invalid
        );
        let fixture = Fixture::new(&source);
        for action in ["reference", "run"] {
            let output = success(fixture.file(action).arg("--").args(&args).output().unwrap());
            assert_eq!(output.stdout, b"true\n");
            assert!(output.stderr.is_empty());
        }
        let executable = fixture.root.join("application");
        success(
            fixture
                .file("build")
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap(),
        );
        let output = success(
            Command::new(&executable)
                .arg("--")
                .args(&args)
                .output()
                .unwrap(),
        );
        assert_eq!(output.stdout, b"true\n");
    }
}
#[test]
fn count_admission_precedes_loading_and_never_discloses_argument_payloads() {
    let fixture = Fixture::new("invalid source");
    for action in ["run", "reference"] {
        let output = fixture
            .command(action)
            .arg(fixture.root.join("missing.rava"))
            .args(["--json", "--"])
            .args(std::iter::repeat_n("PRIVATE-ARGUMENT", 4097))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let diagnostic: Value = serde_json::from_slice(&output.stderr)
            .unwrap_or_else(|_| serde_json::from_slice(&output.stdout).unwrap());
        assert_eq!(
            diagnostic["diagnostics"][0]["code"], "E_LAUNCH",
            "{diagnostic}"
        );
        assert!(!String::from_utf8_lossy(&output.stderr).contains("PRIVATE-ARGUMENT"));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("PRIVATE-ARGUMENT"));
    }
}
#[test]
fn init_publishes_the_narrative_starter_and_preserves_an_existing_destination() {
    let fixture = Fixture::new("");
    let project = fixture.root.join("New project");
    let output = success(
        fixture
            .command("init")
            .arg(&project)
            .args(["--name", "A \"quoted\" project", "--json"])
            .output()
            .unwrap(),
    );
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["published"], true);
    assert_eq!(receipt["name"], "A \"quoted\" project");
    assert_eq!(fs::read_dir(&project).unwrap().count(), 2);
    let source = fs::read(project.join("application.rava")).unwrap();
    assert!(String::from_utf8_lossy(&source).contains("keep those where score > 10"));
    let manifest = project.join("rava.toml");
    for action in ["reference", "run"] {
        let output = success(
            fixture
                .command(action)
                .arg("--manifest")
                .arg(&manifest)
                .output()
                .unwrap(),
        );
        assert_eq!(output.stdout, b"50\n");
    }
    let output = fixture
        .command("init")
        .arg(&project)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["published"], false);
    assert_eq!(fs::read(project.join("application.rava")).unwrap(), source);
    assert_eq!(fs::read_dir(&project).unwrap().count(), 2);
}
