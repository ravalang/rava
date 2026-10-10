//! Rava.Work on both engines (Design 63, sections 5 and 6; Design 112, WP06
//! and WP07 increment 4): plans are validated in order, workers run on their
//! own tasks with fresh Ports, channels are bounded FIFOs that end when every
//! sender finished, and reports count every message. Language 0.2 is not
//! active yet, so the programs compile through the library under that profile.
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

const ALL: &str =
    "[FileRead, FileWrite, Network, Clock, Random, Console, State, Task, Environment, Secret]";

/// A producer sends 20 and 22 and closes; a consumer sums until the end of
/// the channel and closes. A one-item channel makes the producer wait.
const PIPELINE: &str = "def send two(ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  return when call Work.send item(value: 20, to: \"numbers\", using: ports, wait: IO.Wait.Unbounded)
    is perfect with _ then
      yield when call Work.send item(value: 22, to: \"numbers\", using: ports, wait: IO.Wait.Unbounded)
        is perfect with _ then
          yield perfect with 2
        is imperfect with issue then
          yield imperfect with issue
    is imperfect with issue then
      yield imperfect with issue
def produce(ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  let sent be call send two(ports: ports)
  let receipt be call Work.close ports(ports: ports)
  return sent
def drain(ports of Work.Ports of (Int), total of Int) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  return when call Work.receive item(from: \"numbers\", using: ports, wait: IO.Wait.Unbounded)
    is perfect with found then
      yield when found
        is present with value then
          yield call drain(ports: ports, total: total + value)
        is absent then
          yield perfect with total
    is imperfect with issue then
      yield imperfect with issue
def consume(ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  let total be call drain(ports: ports, total: 0)
  let receipt be call Work.close ports(ports: ports)
  return total
def outcomes(of states of List of (Work.WorkerState of (Int, Work.ChannelIssue))) ret List of Int =
  return from states as state
    then transform each to call outcome(of: state) as value
def outcome(of state of Work.WorkerState of (Int, Work.ChannelIssue)) ret Int =
  return when state
    is Work.WorkerState.Settled with result then
      yield when result
        is perfect with value then
          yield value
        is imperfect with _ then
          yield -1
    otherwise
      yield -2
";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-work-{}-{}",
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
            .add("work.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.bundle).with_profile(profile),
        )
    }
    /// The program's output on the reference engine and as a built executable,
    /// each with a TaskAuthority of four tasks.
    fn both(&self, text: &str) -> [String; 2] {
        let program = self
            .compile(text, LanguageProfile::V0_2)
            .unwrap_or_else(|error| panic!("{text}\n{:#?}", error.diagnostics));
        let mut host = Host::memory();
        host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        let grant = host
            .grant(Request {
                file_policy: None,
                provider: None,
                name: "tasks".into(),
                kind: Kind::TaskAuthority,
                root: None,
                maximum: 4,
                persistence: Persistence::Accepted,
            })
            .unwrap();
        let reference =
            rava_reference::execute_with_host(&program, Default::default(), host, vec![grant])
                .unwrap_or_else(|error| panic!("{text}\n{error:?}"))
                .output;
        let profile = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        static BUILDS: AtomicU64 = AtomicU64::new(0);
        let executable = self.root.join(format!(
            "work-program-{}",
            BUILDS.fetch_add(1, Ordering::Relaxed)
        ));
        rava_codegen::build(
            &program,
            &executable,
            &rava_codegen::Toolchain {
                clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
                runtime: profile.join("librava_runtime.a"),
            },
        )
        .unwrap();
        let manifest = self.root.join("rava.toml");
        fs::write(
            &manifest,
            "[grants.tasks]\nkind = \"task\"\nmaximum_tasks = 4\n",
        )
        .unwrap();
        let output = Command::new(&executable)
            .arg("--manifest")
            .arg(&manifest)
            .args(["--grant", "authority=tasks"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        [reference, String::from_utf8(output.stdout).unwrap()]
    }
    /// Both engines print `expected`.
    fn expect(&self, body: &str, expected: &str) {
        let text = format!("domain App\nimport Rava.IO as IO\nimport Rava.Work as Work\n{body}");
        for output in self.both(&text) {
            assert_eq!(output, expected, "{text}");
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run(plans: &str, channels: &str, maximum: &str, wait: &str) -> String {
    format!(
        "call Work.run workers(in: {plans}, channels: {channels}, maximum: {maximum}, wait: {wait}, using: authority)"
    )
}

#[test]
fn a_pipeline_moves_every_message_once_on_both_engines() {
    let fixture = Fixture::new();
    let main = format!(
        "def main(authority of TaskAuthority) ret Pair of (List of Int) and (List of Work.ChannelProgress) requires {ALL} =
  let producer be Work.WorkerPlan {{sends: [\"numbers\"], receives: [], work: function produce}}
  let consumer be Work.WorkerPlan {{sends: [], receives: [\"numbers\"], work: function consume}}
  let numbers be Work.ChannelPlan {{name: \"numbers\", maximum_items: 1, maximum_bytes: 4096}}
  return when {}
    is perfect with report then
      yield (call outcomes(of: report.workers), report.channels)
    is imperfect with _ then
      yield ([], [])
",
        run("[producer, consumer]", "[numbers]", "2", "IO.Wait.Unbounded")
    );
    fixture.expect(
        &format!("{PIPELINE}{main}"),
        "([2, 42], [Rava.Work.ChannelProgress { name: \"numbers\", accepted: 2, delivered: 2, discarded: 0 }])\n",
    );
}

#[test]
fn plans_are_refused_in_order_before_anything_starts() {
    let fixture = Fixture::new();
    let main = |plans: &str, channels: &str, maximum: &str| {
        format!(
            "{PIPELINE}def main(authority of TaskAuthority) ret Option of Work.WorkStop requires {ALL} =
  let producer be Work.WorkerPlan {{sends: [\"numbers\"], receives: [], work: function produce}}
  let consumer be Work.WorkerPlan {{sends: [], receives: [\"numbers\"], work: function consume}}
  let stray be Work.WorkerPlan {{sends: [\"missing\"], receives: [], work: function produce}}
  let numbers be Work.ChannelPlan {{name: \"numbers\", maximum_items: 1, maximum_bytes: 4096}}
  let empty be Work.ChannelPlan {{name: \"numbers\", maximum_items: 0, maximum_bytes: 4096}}
  let bad be Work.ChannelPlan {{name: \"9lives\", maximum_items: 1, maximum_bytes: 1}}
  return when {}
    is perfect with _ then
      yield absent
    is imperfect with failure then
      yield when failure.progress
        is absent then
          yield present with failure.reason
        is present with _ then
          yield absent
",
            run(plans, channels, maximum, "IO.Wait.Unbounded")
        )
    };
    for (plans, channels, maximum, expected) in [
        ("[producer, consumer]", "[numbers]", "0", "InvalidMaximum"),
        (
            "[producer, consumer]",
            "[bad]",
            "1",
            "InvalidName(index(0))",
        ),
        (
            "[producer, consumer]",
            "[numbers, numbers]",
            "1",
            "DuplicateName((index(0), index(1)))",
        ),
        (
            "[producer, consumer]",
            "[empty]",
            "1",
            "InvalidCapacity(index(0))",
        ),
        (
            "[producer, consumer, stray]",
            "[numbers]",
            "1",
            "UnknownPort((index(2), \"missing\"))",
        ),
        (
            "[producer]",
            "[numbers]",
            "1",
            "UnconnectedChannel(index(0))",
        ),
    ] {
        fixture.expect(
            &main(plans, channels, maximum),
            &format!("present(Rava.Work.WorkStop.InvalidPlan(Rava.Work.PlanIssue.{expected}))\n"),
        );
    }
}

#[test]
fn admission_waits_and_empty_plans_settle_without_progress() {
    let fixture = Fixture::new();
    let main = |plans: &str, maximum: &str, wait: &str| {
        format!(
            "{PIPELINE}def no plans() ret List of (Work.WorkerPlan of (Int, Int, Work.ChannelIssue)) =
  return []
def main(authority of TaskAuthority) ret Outcome of (List of Int) because (Option of Work.WorkStop) requires {ALL} =
  let producer be Work.WorkerPlan {{sends: [], receives: [], work: function produce}}
  let deadline be IO.Wait.For with call duration(nanoseconds: 1000000000)
  return when {}
    is perfect with report then
      yield perfect with call outcomes(of: report.workers)
    is imperfect with failure then
      yield when failure.progress
        is absent then
          yield imperfect with present with failure.reason
        is present with _ then
          yield imperfect with absent
",
            run(plans, "[]", maximum, wait)
        )
    };
    // An empty plan settles at once; a worker without channels runs alone.
    fixture.expect(
        &main("call no plans()", "1", "IO.Wait.Immediate"),
        "perfect([])\n",
    );
    // The authority admits four tasks: a maximum of five is refused.
    fixture.expect(
        &main("[producer]", "5", "IO.Wait.Unbounded"),
        "imperfect(present(Rava.Work.WorkStop.AdmissionDenied))\n",
    );
    // A nonempty plan under Immediate has already met its deadline.
    fixture.expect(
        &main("[producer]", "1", "IO.Wait.Immediate"),
        "imperfect(present(Rava.Work.WorkStop.DeadlineExceeded))\n",
    );
    fixture.expect(&main("[producer]", "1", "deadline"), "perfect([-1])\n");
}

#[test]
fn a_scope_deadline_cancels_waiting_workers_and_keeps_progress() {
    let fixture = Fixture::new();
    // The consumer waits for a sender that never sends or finishes.
    let main = format!(
        "def wait for(channel of String, using ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  let first be call Work.receive item(from: channel, using: ports, wait: IO.Wait.Unbounded)
  let receipt be call Work.close ports(ports: ports)
  return when first
    is perfect with _ then
      yield perfect with 1
    is imperfect with issue then
      yield imperfect with issue
def stall(ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  return call wait for(channel: \"numbers\", using: ports)
def hold(ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  return call wait for(channel: \"never\", using: ports)
def main(authority of TaskAuthority) ret Pair of Bool and (List of Work.ChannelProgress) requires {ALL} =
  let waiting be Work.WorkerPlan {{sends: [\"never\"], receives: [\"numbers\"], work: function stall}}
  let silent be Work.WorkerPlan {{sends: [\"numbers\"], receives: [\"never\"], work: function hold}}
  let never be Work.ChannelPlan {{name: \"never\", maximum_items: 1, maximum_bytes: 4096}}
  let numbers be Work.ChannelPlan {{name: \"numbers\", maximum_items: 1, maximum_bytes: 4096}}
  return when {}
    is perfect with report then
      yield (false, report.channels)
    is imperfect with failure then
      yield when failure.progress
        is present with report then
          yield (failure.reason is Work.WorkStop.DeadlineExceeded, report.channels)
        is absent then
          yield (false, [])
",
        run(
            "[waiting, silent]",
            "[numbers, never]",
            "2",
            "IO.Wait.For with call duration(nanoseconds: 100000000)"
        )
    );
    fixture.expect(
        &format!("{PIPELINE}{main}"),
        "(true, [Rava.Work.ChannelProgress { name: \"numbers\", accepted: 0, delivered: 0, discarded: 0 }, Rava.Work.ChannelProgress { name: \"never\", accepted: 0, delivered: 0, discarded: 0 }])\n",
    );
}

#[test]
fn channel_misuse_returns_its_issue_in_order() {
    let fixture = Fixture::new();
    let main = format!(
        "def probe(ports of Work.Ports of (Int)) ret List of String requires [Task] =
  let unknown be call name(of: call Work.send item(value: 1, to: \"elsewhere\", using: ports, wait: IO.Wait.Immediate))
  let wrong be call name(of: call Work.send item(value: 1, to: \"inbox\", using: ports, wait: IO.Wait.Immediate))
  let blocked be call received(of: call Work.receive item(from: \"loop\", using: ports, wait: IO.Wait.Immediate))
  let finished be call name(of: call Work.finish sending(on: \"loop\", using: ports))
  let again be call name(of: call Work.send item(value: 1, to: \"loop\", using: ports, wait: IO.Wait.Immediate))
  return [unknown, wrong, blocked, finished, again]
def name with any Value(of result of Outcome of Value because Work.ChannelIssue) ret String =
  return when result
    is perfect with _ then
      yield \"perfect\"
    is imperfect with issue then
      yield when issue
        is Work.ChannelIssue.InvalidPort then
          yield \"InvalidPort\"
        is Work.ChannelIssue.WrongDirection then
          yield \"WrongDirection\"
        is Work.ChannelIssue.Finished then
          yield \"Finished\"
        is Work.ChannelIssue.WouldBlock then
          yield \"WouldBlock\"
        otherwise
          yield \"other\"
def received(of result of Outcome of (Option of Int) because Work.ChannelIssue) ret String =
  return call name(of: result)
def checker(ports of Work.Ports of (Int)) ret Outcome of (List of String) because Unit requires [Task] =
  let names be call probe(ports: ports)
  let receipt be call Work.close ports(ports: ports)
  return perfect with names
def quiet(ports of Work.Ports of (Int)) ret Outcome of (List of String) because Unit requires [Task] =
  let receipt be call Work.close ports(ports: ports)
  return perfect with []
def main(authority of TaskAuthority) ret List of (Work.WorkerState of (List of String, Unit)) requires {ALL} =
  let checking be Work.WorkerPlan {{sends: [\"loop\"], receives: [\"inbox\", \"loop\"], work: function checker}}
  let other be Work.WorkerPlan {{sends: [\"inbox\"], receives: [], work: function quiet}}
  let inbox be Work.ChannelPlan {{name: \"inbox\", maximum_items: 1, maximum_bytes: 4096}}
  let loop be Work.ChannelPlan {{name: \"loop\", maximum_items: 1, maximum_bytes: 4096}}
  return when {}
    is perfect with report then
      yield report.workers
    is imperfect with _ then
      yield []
",
        run(
            "[checking, other]",
            "[inbox, loop]",
            "2",
            "IO.Wait.Unbounded"
        )
    );
    let [reference, native] = fixture.both(&format!(
        "domain App\nimport Rava.IO as IO\nimport Rava.Work as Work\n{main}"
    ));
    for output in [reference, native] {
        assert!(
            output.contains(
                "Settled(perfect([\"InvalidPort\", \"WrongDirection\", \"WouldBlock\", \"perfect\", \"Finished\"]))"
            ),
            "{output}"
        );
    }
}

#[test]
fn ports_stay_with_their_worker() {
    let fixture = Fixture::new();
    let header = "domain App\nimport Rava.IO as IO\nimport Rava.Work as Work\n";
    for (body, code) in [
        // A work callback must close its Ports, not merely borrow it.
        ("def leak(ports of Work.Ports of (Int)) ret Outcome of Int because Unit requires [Task] =\n  return perfect with 1\ndef main() ret Int =\n  let plan be Work.WorkerPlan {sends: [], receives: [], work: function leak}\n  return 1\n".to_owned(), "E_INTERFACE"),
        // A Ports cannot leave its worker in the result.
        (format!("def keep(ports of Work.Ports of (Int)) ret Outcome of (Work.Ports of (Int)) because Unit requires [Task] =\n  return perfect with ports\ndef main(authority of TaskAuthority) ret Int requires {ALL} =\n  let plan be Work.WorkerPlan {{sends: [], receives: [], work: function keep}}\n  return when call Work.run workers(in: [plan], channels: [], maximum: 1, wait: IO.Wait.Unbounded, using: authority)\n    is perfect with _ then\n      yield 1\n    is imperfect with _ then\n      yield 0\n"), "E_RESOURCE"),
        // A program can neither build nor read a Ports.
        ("def main() ret Int =\n  let forged be Work.Ports {handle: 1}\n  return 1\n".to_owned(), "E_PRIVATE"),
        ("def peek(ports of Work.Ports of (Int)) ret Int requires [Task] =\n  let handle be ports.handle\n  let receipt be call Work.close ports(ports: ports)\n  return handle\ndef main() ret Int =\n  return 1\n".to_owned(), "E_PRIVATE"),
    ] {
        let text = format!("{header}{body}");
        let error = fixture.compile(&text, LanguageProfile::V0_2).unwrap_err();
        assert_eq!(error.diagnostics[0].code, code, "{text}\n{:?}", error.diagnostics);
    }
}

#[test]
fn language_0_1_cannot_import_rava_work() {
    let fixture = Fixture::new();
    let error = fixture
        .compile(
            "domain App\nimport Rava.Work as Work\ndef main() ret Int =\n  return 1\n",
            LanguageProfile::V0_1,
        )
        .unwrap_err();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| &*diagnostic.message == "`Rava.Work` needs language 0.0.2."),
        "{:?}",
        error.diagnostics
    );
}
