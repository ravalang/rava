//! Optional grant parameters, `Option of` a grant kind, in language 0.0.3: unbound or
//! uninstallable bindings give `absent`, required parameters keep exact validation.
#![cfg(unix)]
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const CACHE: &str = "domain App

def main(cache of Option of FileRead) ret String requires [FileRead] =
  return when cache
    is present with reads then
      yield \"present\"
    is absent then
      yield \"absent\"
";

const BOTH: &str = "domain App

def main(input of FileRead, cache of Option of FileRead) ret String requires [FileRead] =
  return when cache
    is present with reads then
      yield \"present\"
    is absent then
      yield \"absent\"
";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-optional-grants-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("cache")).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("cache.rava"), CACHE).unwrap();
        fs::write(root.join("both.rava"), BOTH).unwrap();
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
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}
fn said(output: &Output, expected: &str) {
    assert!(
        output.status.success() && stdout(output).trim() == expected,
        "stdout={} stderr={}",
        stdout(output),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn an_optional_grant_is_present_when_bound_and_absent_otherwise_in_both_engines() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("missing.toml"),
        "schema = 2\nprofile = \"local-v1\"\n[bindings]\ncache = \"gone\"\n[grants.gone]\nkind = \"file-read\"\nroot = \"no-such-folder\"\nactions = [\"read\"]\nrecursive = true\n",
    )
    .unwrap();
    for action in ["run", "reference"] {
        said(
            &fixture.rava(&[action, "cache.rava", "--read", "cache=cache"]),
            "present",
        );
        said(&fixture.rava(&[action, "cache.rava"]), "absent");
        // A binding whose grant cannot be installed also gives absent.
        said(
            &fixture.rava(&[action, "cache.rava", "--grants", "missing.toml"]),
            "absent",
        );
    }
    // The plan says why.
    let plan = fixture.rava(&["plan", "cache.rava", "--grants", "missing.toml"]);
    let text = stdout(&plan);
    assert!(plan.status.success(), "{text}");
    assert!(text.contains("cache: optional file-read, absent"), "{text}");
    let unbound = stdout(&fixture.rava(&["plan", "cache.rava"]));
    assert!(
        unbound.contains("absent (no binding): unbound"),
        "{unbound}"
    );
}

#[test]
fn a_built_program_takes_its_optional_grant_from_flags() {
    let fixture = Fixture::new();
    let exe = fixture.root.join("cache-bin");
    let built = fixture.rava(&["build", "cache.rava", "-o", exe.to_str().unwrap()]);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    said(
        &fixture
            .command(&exe)
            .args(["--read", "cache=cache"])
            .output()
            .unwrap(),
        "present",
    );
    said(&fixture.command(&exe).output().unwrap(), "absent");
}

#[test]
fn required_parameters_keep_exact_validation_beside_an_optional_one() {
    let fixture = Fixture::new();
    let output = fixture.rava(&["run", "both.rava", "--read", "cache=cache"]);
    assert!(!output.status.success(), "{}", stdout(&output));
    said(
        &fixture.rava(&["run", "both.rava", "--read", "input=cache"]),
        "absent",
    );
}

#[test]
fn the_description_marks_an_optional_grant() {
    let fixture = Fixture::new();
    let output = fixture.rava(&["inspect", "--permissions", "cache.rava"]);
    let text = stdout(&output);
    assert!(output.status.success(), "{text}");
    assert!(
        text.contains("cache: file-read (Option of FileRead), optional"),
        "{text}"
    );
}

#[test]
fn language_0_0_2_refuses_an_optional_grant_and_names_0_0_3() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("rava.toml"),
        "[project]\nname = \"old\"\nlanguage = \"0.0.2\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[grants]\n\n[modules]\nApp = \"cache.rava\"\n",
    )
    .unwrap();
    let output = fixture.rava(&["run", "--manifest", "rava.toml"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(errors.contains("0.0.3"), "{errors}");
}
