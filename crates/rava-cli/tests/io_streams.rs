//! Rava.IO's readers and writers on both engines (Design 63, sections 1 to 3;
//! Design 112, WP06 and WP07 increment 5). The test registration's memory
//! readers and pipes stand in for adapters: reads return 1..maximum bytes or
//! the end, writes report exact progress, closes consume on both branches and
//! revocation denies use but admits close. Language 0.2 is not active yet, so
//! the programs compile through the library under that profile, with the
//! registration enabled.
#![cfg(unix)]
use rava_compiler::standard::StandardContext;
use rava_core::LanguageProfile;
use rava_host::{Host, IOWorkPolicy, RELEASE_CLEANUP_GRACE};
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

const EFFECTS: &str = "[FileRead, FileWrite, Network, Console, State]";

/// Bytes as text, and a read as its text, the end, or its stop with the
/// bytes it obtained.
const HELPERS: &str = "def text(of bytes of Bytes) ret String =
  return when call decode utf8(from: bytes)
    is perfect with value then
      yield value
    is imperfect with _ then
      yield \"?\"
def shown(read of Outcome of (Option of Bytes) because IO.ReadFailure of (String)) ret Outcome of String because (Pair of (IO.IOStop of (String)) and String) =
  return when read
    is perfect with found then
      yield when found
        is present with bytes then
          yield perfect with call text(of: bytes)
        is absent then
          yield perfect with \"end\"
    is imperfect with failure then
      yield imperfect with (failure.reason, call text(of: failure.content))
";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-streams-{}-{}",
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
        registration: bool,
    ) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
        let source = SourceStore::default()
            .add("streams.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let context = StandardContext::from_root(&self.bundle).with_profile(LanguageProfile::V0_2);
        let context = if registration {
            context.with_test_registration()
        } else {
            context
        };
        rava_compiler::compile_with_context(&source, &context)
    }
    /// The program's output on the reference engine, with a memory host that
    /// installed the registration, and as a built executable, whose launch
    /// installs it because the program uses its operations.
    fn both(&self, text: &str) -> [String; 2] {
        let program = self
            .compile(text, true)
            .unwrap_or_else(|error| panic!("{text}\n{:#?}", error.diagnostics));
        assert!(program.test_registration());
        let mut host = Host::memory();
        host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        host.install_test_io().unwrap();
        let reference =
            rava_reference::execute_with_host(&program, Default::default(), host, vec![])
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
            "streams-program-{}",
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
        let output = Command::new(&executable).output().unwrap();
        assert!(
            output.status.success(),
            "{text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        [reference, String::from_utf8(output.stdout).unwrap()]
    }
    /// Both engines print `expected`.
    fn expect(&self, body: &str, expected: &str) {
        let text = format!("domain App\nimport Rava.IO as IO\n{HELPERS}{body}");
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

#[test]
fn reads_return_one_to_maximum_bytes_then_the_end_on_both_engines() {
    let fixture = Fixture::new();
    fixture.expect(
        &format!(
            "def main() ret Pair of (List of (Outcome of String because (Pair of (IO.IOStop of (String)) and String))) and (Outcome of Unit because IO.CloseFailure of (String)) requires {EFFECTS} =
  let reader be call _rava_test_memory_reader(content: call encode utf8(from: \"abcdef\"), chunk: 4, failing: absent)
  let zero be call IO.read bytes(from: reader, maximum: 0, wait: IO.Wait.Immediate)
  let first be call IO.read bytes(from: reader, maximum: 3, wait: IO.Wait.Immediate)
  let second be call IO.read bytes(from: reader, maximum: 8, wait: IO.Wait.Immediate)
  let third be call IO.read bytes(from: reader, maximum: 8, wait: IO.Wait.Unbounded)
  let fourth be call IO.read bytes(from: reader, maximum: 8, wait: IO.Wait.Immediate)
  let late be call IO.read bytes(from: reader, maximum: 0, wait: IO.Wait.Immediate)
  let closed be call IO.close reader(reader: reader)
  return ([call shown(read: zero), call shown(read: first), call shown(read: second), call shown(read: third), call shown(read: fourth), call shown(read: late)], closed)
"
        ),
        "([imperfect((Rava.IO.IOStop of (String).InvalidLimit, \"\")), perfect(\"abc\"), perfect(\"def\"), perfect(\"end\"), perfect(\"end\"), imperfect((Rava.IO.IOStop of (String).InvalidLimit, \"\"))], perfect(()))\n",
    );
}

#[test]
fn a_failing_read_returns_the_bytes_it_obtained_once_on_both_engines() {
    let fixture = Fixture::new();
    fixture.expect(
        &format!(
            "def main() ret Pair of (List of (Outcome of String because (Pair of (IO.IOStop of (String)) and String))) and (Outcome of Unit because IO.CloseFailure of (String)) requires {EFFECTS} =
  let reader be call _rava_test_memory_reader(content: call encode utf8(from: \"abcdef\"), chunk: 8, failing: present with 4)
  let failed be call IO.read bytes(from: reader, maximum: 8, wait: IO.Wait.Immediate)
  let again be call IO.read bytes(from: reader, maximum: 8, wait: IO.Wait.Immediate)
  let closed be call IO.close reader(reader: reader)
  return ([call shown(read: failed), call shown(read: again)], closed)
"
        ),
        "([imperfect((Rava.IO.IOStop of (String).Domain(\"injected read failure\"), \"abcd\")), imperfect((Rava.IO.IOStop of (String).Domain(\"injected read failure\"), \"\"))], perfect(()))\n",
    );
}

/// The outcomes of one pipe's operations, in the order main performs them.
const PIPE_REPORT: &str = "type Report has
  blocked of Outcome of String because (Pair of (IO.IOStop of (String)) and String)
  and empty of Outcome of IO.WriteProgress because IO.WriteFailure of (String)
  and partial of Outcome of IO.WriteProgress because IO.WriteFailure of (String)
  and first of Outcome of String because (Pair of (IO.IOStop of (String)) and String)
  and rest of Outcome of IO.WriteProgress because IO.WriteFailure of (String)
  and flushed of Outcome of String because IO.FlushFailure of (String, String)
  and closed of IO.ConnectionClose of (String)
";

#[test]
fn a_pipe_carries_writes_with_exact_progress_on_both_engines() {
    let fixture = Fixture::new();
    fixture.expect(
        &format!(
            "{PIPE_REPORT}def main() ret Report requires {EFFECTS} =
  let pipe be call _rava_test_memory_pipe(capacity: 4, chunk: 8)
  let blocked be call IO.read bytes(from: pipe.input, maximum: 8, wait: IO.Wait.Immediate)
  let empty be call IO.write bytes(content: call encode utf8(from: \"\"), to: pipe.output, wait: IO.Wait.Immediate)
  let partial be call IO.write bytes(content: call encode utf8(from: \"hello\"), to: pipe.output, wait: IO.Wait.Immediate)
  let first be call IO.read bytes(from: pipe.input, maximum: 8, wait: IO.Wait.Immediate)
  let rest be call IO.write bytes(content: call encode utf8(from: \"o\"), to: pipe.output, wait: IO.Wait.Unbounded)
  let flushed be call IO.flush writer(writer: pipe.output, wait: IO.Wait.Immediate)
  let closed be call IO.close connection(connection: pipe)
  return Report {{blocked: call shown(read: blocked), empty: empty, partial: partial, first: call shown(read: first), rest: rest, flushed: flushed, closed: closed}}
"
        ),
        "Report { blocked: imperfect((Rava.IO.IOStop of (String).WouldBlock, \"\")), empty: perfect(Rava.IO.WriteProgress { accepted: 0, uncertain: 0 }), partial: imperfect(Rava.IO.WriteFailure of (String) { reason: Rava.IO.IOStop of (String).WouldBlock, progress: Rava.IO.WriteProgress { accepted: 4, uncertain: 0 } }), first: perfect(\"hell\"), rest: perfect(Rava.IO.WriteProgress { accepted: 1, uncertain: 0 }), flushed: perfect(\"5 bytes\"), closed: Rava.IO.ConnectionClose of (String) { input: perfect(()), output: perfect(()) } }\n",
    );
}

#[test]
fn closing_one_direction_ends_or_closes_the_other_on_both_engines() {
    let fixture = Fixture::new();
    // A closed writer ends the input once the queue drains; a closed reader
    // makes the writer's next write Closed.
    fixture.expect(
        &format!(
            "type Ends has
  written of Outcome of IO.WriteProgress because IO.WriteFailure of (String)
  and reads of List of (Outcome of String because (Pair of (IO.IOStop of (String)) and String))
  and refused of Outcome of IO.WriteProgress because IO.WriteFailure of (String)
  and closes of List of (Outcome of Unit because IO.CloseFailure of (String))
def main() ret Ends requires {EFFECTS} =
  let ending be call _rava_test_memory_pipe(capacity: 8, chunk: 8)
  let written be call IO.write bytes(content: call encode utf8(from: \"tail\"), to: ending.output, wait: IO.Wait.Immediate)
  let first_close be call IO.close writer(writer: ending.output)
  let tail be call IO.read bytes(from: ending.input, maximum: 8, wait: IO.Wait.Unbounded)
  let ended be call IO.read bytes(from: ending.input, maximum: 8, wait: IO.Wait.Unbounded)
  let second_close be call IO.close reader(reader: ending.input)
  let closing be call _rava_test_memory_pipe(capacity: 8, chunk: 8)
  let third_close be call IO.close reader(reader: closing.input)
  let refused be call IO.write bytes(content: call encode utf8(from: \"x\"), to: closing.output, wait: IO.Wait.Unbounded)
  let fourth_close be call IO.close writer(writer: closing.output)
  return Ends {{written: written, reads: [call shown(read: tail), call shown(read: ended)], refused: refused, closes: [first_close, second_close, third_close, fourth_close]}}
"
        ),
        "Ends { written: perfect(Rava.IO.WriteProgress { accepted: 4, uncertain: 0 }), reads: [perfect(\"tail\"), perfect(\"end\")], refused: imperfect(Rava.IO.WriteFailure of (String) { reason: Rava.IO.IOStop of (String).Closed, progress: Rava.IO.WriteProgress { accepted: 0, uncertain: 0 } }), closes: [perfect(()), perfect(()), perfect(()), perfect(())] }\n",
    );
}

#[test]
fn revocation_denies_use_and_still_admits_close_on_both_engines() {
    let fixture = Fixture::new();
    fixture.expect(
        &format!(
            "def main() ret Pair of (Pair of (Outcome of String because (Pair of (IO.IOStop of (String)) and String)) and (Outcome of IO.WriteProgress because IO.WriteFailure of (String))) and (IO.ConnectionClose of (String)) requires {EFFECTS} =
  let pipe be call _rava_test_memory_pipe(capacity: 4, chunk: 8)
  let revoked be call _rava_test_revoke_memory_adapters()
  let read be call IO.read bytes(from: pipe.input, maximum: 1, wait: IO.Wait.Immediate)
  let written be call IO.write bytes(content: call encode utf8(from: \"x\"), to: pipe.output, wait: IO.Wait.Immediate)
  let closed be call IO.close connection(connection: pipe)
  return ((call shown(read: read), written), closed)
"
        ),
        "((imperfect((Rava.IO.IOStop of (String).Denied, \"\")), imperfect(Rava.IO.WriteFailure of (String) { reason: Rava.IO.IOStop of (String).Denied, progress: Rava.IO.WriteProgress { accepted: 0, uncertain: 0 } })), Rava.IO.ConnectionClose of (String) { input: perfect(()), output: perfect(()) })\n",
    );
}

#[test]
fn waits_are_checked_before_the_driver_on_both_engines() {
    let fixture = Fixture::new();
    // A duration beyond the host's timers is InvalidLimit; a wait that passes
    // with no input is DeadlineExceeded; an empty write succeeds before its
    // wait is examined.
    fixture.expect(
        &format!(
            "def main() ret Pair of (Pair of (List of (Outcome of String because (Pair of (IO.IOStop of (String)) and String))) and (Outcome of IO.WriteProgress because IO.WriteFailure of (String))) and (IO.ConnectionClose of (String)) requires {EFFECTS} =
  let pipe be call _rava_test_memory_pipe(capacity: 4, chunk: 8)
  let huge be IO.Wait.For with call duration(nanoseconds: 1000000000000000000000000000000)
  let beyond be call IO.read bytes(from: pipe.input, maximum: 1, wait: huge)
  let expired be call IO.read bytes(from: pipe.input, maximum: 1, wait: IO.Wait.For with call duration(nanoseconds: 20000000))
  let empty be call IO.write bytes(content: call encode utf8(from: \"\"), to: pipe.output, wait: huge)
  let closed be call IO.close connection(connection: pipe)
  return (([call shown(read: beyond), call shown(read: expired)], empty), closed)
"
        ),
        "(([imperfect((Rava.IO.IOStop of (String).InvalidLimit, \"\")), imperfect((Rava.IO.IOStop of (String).DeadlineExceeded, \"\"))], perfect(Rava.IO.WriteProgress { accepted: 0, uncertain: 0 })), Rava.IO.ConnectionClose of (String) { input: perfect(()), output: perfect(()) })\n",
    );
}

#[test]
fn the_test_operations_resolve_only_with_the_registration() {
    let fixture = Fixture::new();
    let text = format!(
        "domain App\nimport Rava.IO as IO\ndef main() ret Outcome of Unit because IO.CloseFailure of (String) requires {EFFECTS} =\n  let reader be call _rava_test_memory_reader(content: call encode utf8(from: \"a\"), chunk: 1, failing: absent)\n  return call IO.close reader(reader: reader)\n"
    );
    let error = fixture.compile(&text, false).unwrap_err();
    assert!(
        error
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("_rava_test_memory_reader")),
        "{:#?}",
        error.diagnostics
    );
    let program = fixture.compile(&text, true).unwrap();
    assert!(program.test_registration());
    // A program without the operations launches without the registration.
    let plain = fixture
        .compile(
            "domain App\nimport Rava.IO as IO\ndef main() ret Int =\n  return 1\n",
            true,
        )
        .unwrap();
    assert!(!plain.test_registration());
    assert!(!rava_runtime::program_host(&plain).unwrap().has_test_io());
    assert!(rava_runtime::program_host(&program).unwrap().has_test_io());
}

#[test]
fn readers_and_writers_are_affine_and_cannot_be_forged() {
    let fixture = Fixture::new();
    let header = "domain App\nimport Rava.IO as IO\n";
    let acquire = "  let reader be call _rava_test_memory_reader(content: call encode utf8(from: \"a\"), chunk: 1, failing: absent)\n";
    for body in [
        // Forged: Reader is a closed type.
        format!(
            "def main() ret Int requires {EFFECTS} =\n  let forged be IO.Reader {{handle: 1}}\n  return 1\n"
        ),
        // Leaked: a reader must be closed.
        format!("def main() ret Int requires {EFFECTS} =\n{acquire}  return 1\n"),
        // Used after close.
        format!(
            "def main() ret Outcome of Unit because IO.CloseFailure of (String) requires {EFFECTS} =\n{acquire}  let closed be call IO.close reader(reader: reader)\n  return call IO.close reader(reader: reader)\n"
        ),
        // Copied into two owners.
        format!(
            "def main() ret Int requires {EFFECTS} =\n{acquire}  let pair be (reader, reader)\n  return 1\n"
        ),
    ] {
        let text = format!("{header}{body}");
        assert!(fixture.compile(&text, true).is_err(), "{text}");
    }
}
