//! Rava.IO's deadlines and waits on both engines (Design 63, sections 1 and 4;
//! Design 112, WP06 and WP07 increment 3). `deadline after` checks the Clock
//! grant, then the monotonic clock, then the range; a Deadline is opaque and
//! renders only its name. Language 0.2 is not active yet, so the programs
//! compile through the library under that profile.
#![cfg(unix)]
use rava_compiler::standard::StandardContext;
use rava_core::LanguageProfile;
use rava_host::{Host, IOWorkPolicy, Kind, Persistence, RELEASE_CLEANUP_GRACE, Request};
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

/// Deadlines after 0 and one second fit; 2^64 nanoseconds does not.
const PROGRAM: &str = "domain App
import Rava.IO as IO
def describe(after nanoseconds of Nat, using clock of Clock) ret String requires [Clock] =
  return when call IO.deadline after(duration: call duration(nanoseconds: nanoseconds), using: clock)
    is perfect with _ then
      yield \"made\"
    is imperfect with issue then
      yield when issue
        is IO.DeadlineIssue.Denied then
          yield \"denied\"
        is IO.DeadlineIssue.Unavailable then
          yield \"unavailable\"
        is IO.DeadlineIssue.OutOfRange then
          yield \"out of range\"
def main(clock of Clock) ret List of String requires [Clock] =
  return [call describe(after: 0, using: clock), call describe(after: 1000000000, using: clock), call describe(after: 18446744073709551616, using: clock)]
";
const MADE: &str = "[\"made\", \"made\", \"out of range\"]\n";

/// Every Wait case, one with a Deadline payload; a Deadline renders only its name.
const WAITS: &str = "domain App
import Rava.IO as IO
def kind(of wait of IO.Wait) ret String =
  return when wait
    is IO.Wait.Immediate then
      yield \"immediate\"
    is IO.Wait.For with _ then
      yield \"for\"
    is IO.Wait.Until with _ then
      yield \"until\"
    is IO.Wait.Unbounded then
      yield \"unbounded\"
def main(clock of Clock) ret String requires [Clock] =
  let five be call duration(nanoseconds: 5)
  return when call IO.deadline after(duration: five, using: clock)
    is perfect with deadline then
      yield call concatenate(left: call kind(of: IO.Wait.Until with deadline), right: call concatenate(left: call kind(of: IO.Wait.For with five), right: call concatenate(left: call kind(of: IO.Wait.Immediate), right: call kind(of: IO.Wait.Unbounded))))
    is imperfect with _ then
      yield \"failed\"
";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-io-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self { root, bundle }
    }
    fn compile(
        &self,
        text: &str,
        profile: LanguageProfile,
    ) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
        let source = SourceStore::default()
            .add("io.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.bundle).with_profile(profile),
        )
    }
    /// Build `program` and run it with a Clock grant selected by a manifest.
    fn native(&self, program: &rava_core::VerifiedProgram) -> String {
        let profile = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let executable = self.root.join("io-program");
        rava_codegen::build(
            program,
            &executable,
            &rava_codegen::Toolchain {
                clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
                runtime: profile.join("librava_runtime.a"),
            },
        )
        .unwrap();
        let manifest = self.root.join("rava.toml");
        fs::write(&manifest, "[grants.clock]\nkind = \"clock\"\n").unwrap();
        let output = Command::new(&executable)
            .arg("--manifest")
            .arg(&manifest)
            .args(["--grant", "clock=clock"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn clock_request() -> Request {
    Request {
        file_policy: None,
        provider: None,
        name: "clock".into(),
        kind: Kind::Clock,
        root: None,
        maximum: 1,
        persistence: Persistence::Accepted,
    }
}

/// Run `program` on the reference engine with a memory host's Clock grant.
fn reference(program: &rava_core::VerifiedProgram, reading: Option<u64>) -> String {
    let mut host = Host::memory();
    host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    host.set_monotonic(reading).unwrap();
    let grant = host.grant(clock_request()).unwrap();
    rava_reference::execute_with_host(program, Default::default(), host, vec![grant])
        .unwrap()
        .output
}

#[test]
fn deadlines_check_the_grant_then_the_clock_then_the_range() {
    let fixture = Fixture::new();
    let program = fixture.compile(PROGRAM, LanguageProfile::V0_2).unwrap();
    assert_eq!(reference(&program, Some(1_000)), MADE);
    assert_eq!(
        reference(&program, None),
        "[\"unavailable\", \"unavailable\", \"unavailable\"]\n"
    );
    // A launch refuses a revoked or foreign grant before entry, so Denied is
    // observed through the host's own tests.
    // The reference launch reads the process monotonic clock.
    let selected = rava_host::launch_selections(
        "[grants.clock]\nkind = \"clock\"\n",
        &fixture.root,
        &["clock=clock".into()],
        &[("clock".into(), "Clock".into())],
    )
    .unwrap();
    let result = rava_reference::execute_with_selections_and_arguments(
        &program,
        Default::default(),
        selected,
        &[],
    )
    .unwrap();
    assert_eq!(result.output, MADE);
}

#[test]
fn a_built_executable_makes_deadlines_from_its_launch_clock() {
    let fixture = Fixture::new();
    let program = fixture.compile(PROGRAM, LanguageProfile::V0_2).unwrap();
    assert_eq!(fixture.native(&program), MADE);
}

#[test]
fn every_wait_case_holds_its_payload_on_both_engines() {
    let fixture = Fixture::new();
    let program = fixture.compile(WAITS, LanguageProfile::V0_2).unwrap();
    let expected = "untilforimmediateunbounded\n";
    assert_eq!(reference(&program, Some(0)), expected);
    assert_eq!(fixture.native(&program), expected);
}

#[test]
fn a_deadline_renders_only_its_name() {
    let fixture = Fixture::new();
    let program = fixture
        .compile(
            "domain App\nimport Rava.IO as IO\ndef main(clock of Clock) ret Outcome of IO.Deadline because IO.DeadlineIssue requires [Clock] =\n  return call IO.deadline after(duration: call duration(nanoseconds: 7), using: clock)\n",
            LanguageProfile::V0_2,
        )
        .unwrap();
    assert_eq!(reference(&program, Some(0)), "perfect(Deadline)\n");
    assert_eq!(fixture.native(&program), "perfect(Deadline)\n");
}

#[test]
fn a_program_cannot_forge_read_or_compare_a_deadline() {
    let fixture = Fixture::new();
    let header = "domain App\nimport Rava.IO as IO\n";
    let made = "  return when call IO.deadline after(duration: call duration(nanoseconds: 1), using: clock)\n    is perfect with deadline then\n";
    for body in [
        "def main() ret Bool =\n  let forged be IO.Deadline {domain: 1, instant: 0}\n  return true\n".to_owned(),
        format!(
            "def main(clock of Clock) ret Int requires [Clock] =\n{made}      yield deadline.instant\n    is imperfect with _ then\n      yield 0\n"
        ),
        format!(
            "def main(clock of Clock) ret Bool requires [Clock] =\n{made}      yield deadline == deadline\n    is imperfect with _ then\n      yield false\n"
        ),
        // A same-spelled project type cannot stand in for the Deadline.
        "type Deadline has\n  domain of Int\n  and instant of Int\ndef main() ret Bool =\n  let fake be IO.Wait.Until with Deadline {domain: 1, instant: 0}\n  return true\n".to_owned(),
    ] {
        let text = format!("{header}{body}");
        assert!(
            fixture.compile(&text, LanguageProfile::V0_2).is_err(),
            "{text}"
        );
    }
}

#[test]
fn language_0_1_cannot_import_rava_io() {
    let fixture = Fixture::new();
    let error = fixture.compile(PROGRAM, LanguageProfile::V0_1).unwrap_err();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| &*diagnostic.message == "`Rava.IO` needs language 0.0.2."),
        "{:?}",
        error.diagnostics
    );
}
