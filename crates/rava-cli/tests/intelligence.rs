#[path = "support/service_host.rs"]
mod service_host;
use rava_services::{contracts::*, intelligence::*};
use serde_json::{Value, json};
use service_host::*;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "rava-intelligence-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        fs::write(
            p.join("input.wav"),
            include_bytes!("../../rava-media/tests/fixtures/tone.wav"),
        )
        .unwrap();
        Self(p)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn checked(o: Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        o.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}
fn speech_body() -> Value {
    json!({"task":"transcribe","text":"Olá mundo","language":"portuguese","duration":0.256,"segments":[{"start":0,"end":0.256,"text":"Olá mundo"}]})
}
fn summary_body(complete: bool, status: &str) -> Value {
    let content = json!({"language":"pt","paragraphs":["Resumo da reunião."],"references":if complete{json!(["unit:0"])}else{json!([])},"complete":complete});
    json!({"object":"response","id":"response-1","model":"fixture-model","status":status,"error":null,"incomplete_details":if status=="incomplete"{json!({"reason":"max_output_tokens"})}else{Value::Null},"output":[{"type":"message","role":"assistant","status":status,"content":[{"type":"output_text","text":content.to_string()}]}]})
}
fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    rava_source::SourceStore::default()
        .add("intelligence.rava", text.as_bytes(), Default::default())
        .unwrap()
}
const SUMMARY: &str = r#"def main(using grant of ProviderGrant) ret Outcome of Summary because TextServiceIssue requires [Network] =
  let provider be when call configure text(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with TextServiceIssue.Denied
  return call summarize text(from: text"Meeting notes.", using: provider)
"#;
const SPEECH: &str = r#"def main(input reader of FileRead, using grant of ProviderGrant) ret Outcome of Transcript because SpeechIssue requires [FileRead, Network] =
  let provider be when call configure speech(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with SpeechIssue.Denied
  let path be when call path(value: "input.wav")
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with SpeechIssue.Denied
  let bytes be when call read file(from: path, using: reader)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with SpeechIssue.Denied
  let audio be when call decode audio(from: bytes)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with SpeechIssue.InvalidResponse
  return call transcribe audio(from: audio, using: provider)
"#;
fn program(text: &str) -> rava_core::VerifiedProgram {
    rava_compiler::compile(&source(text)).unwrap_or_else(|e| panic!("{e:?}\n{text}"))
}
/// A standalone program that imports bundled modules, checked against a fresh library payload.
fn library_program(f: &Fixture, text: &str) -> rava_core::VerifiedProgram {
    let root = f.0.join("library");
    if !root.exists() {
        rava_stdlib::write_payload(&root).unwrap();
    }
    let context = rava_compiler::standard::StandardContext::from_root(root)
        .with_profile(rava_core::LanguageProfile::CURRENT);
    rava_compiler::package::Package::standalone_with_context(source(text), &context)
        .unwrap_or_else(|e| panic!("{e:?}\n{text}"))
        .compile(None)
        .unwrap_or_else(|e| panic!("{e:?}\n{text}"))
}
const DECISION_NOTES: &str = "The team agreed the budget --- and will plan the routes next.";
const DECISIONS: &str = r#"import Rava.Decisions as Decisions
import Rava.Binary as Binary

def main(using grant of ProviderGrant) ret Outcome of String because Decisions.DecisionIssue requires [Network] =
  let bytes be (call Binary.decode hex(from: "$IMAGE_HEX"))? otherwise call encode utf8(from: "")
  let image be when call Decisions.decode image(from: bytes)
    is perfect with image then yield image
    is imperfect with _ then return imperfect with Decisions.DecisionIssue.InvalidResponse
  let budget be Decisions.Question.Predicate with Decisions.PredicateQuestion {name: "budget", ask: "Is a budget agreed?", image: present with image}
  let step be Decisions.Question.Choice with Decisions.ChoiceQuestion {
    name: "first_step",
    ask: "What happens first?",
    choices: [
      Decisions.Choice {value: "routes", meaning: "Plan the routes"},
      Decisions.Choice {value: "budget", meaning: "Agree the budget"}
    ],
    image: absent
  }
  let notes be text"The team agreed the budget --- and will plan the routes next."
  let decided be (call Decisions.decide(questions: [budget, step], from: [Decisions.Evidence.Words with notes, Decisions.Evidence.Picture with image, Decisions.Evidence.Data with json"""{"kind":"fixture"}"""], using: grant))?
  let probability be (call Decisions.probability of(name: "budget", in: decided.answers))? otherwise 0
  let chosen be (call Decisions.choice of(name: "first_step", in: decided.answers))? otherwise "none"
  return perfect with "budget ${probability}, first ${chosen}"
"#;
fn native(f: &Fixture, program: &rava_core::VerifiedProgram) -> PathBuf {
    let ir = rava_codegen::emit(program).unwrap();
    assert_eq!(ir.matches("define i32 @main()").count(), 1);
    assert_eq!(ir.matches("  call void @rava_launch()\n").count(), 1);
    let ir = ir
        .replace("define i32 @main()", "define i32 @rava_program_main()")
        .replace(
            "  call void @rava_launch()\n",
            "  call void @fixture_install()\n  call void @rava_launch()\n",
        )
        + "\ndeclare void @fixture_install()\n";
    let object = f.0.join("program.o");
    fs::write(f.0.join("program.ll"), ir).unwrap();
    checked(
        Command::new(std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()))
            .args(["-Wno-override-module", "-O0", "-x", "ir", "-c"])
            .arg(f.0.join("program.ll"))
            .arg("-o")
            .arg(&object)
            .output()
            .unwrap(),
    );
    let support = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support/service_host.rs");
    let pure = program.functions()[program.entry().unwrap().0]
        .parameters
        .is_empty();
    let wrapper = format!(
        r#"#[path={support:?}] mod service_host;
use std::time::Duration;
#[unsafe(no_mangle)]pub extern "C" fn fixture_install(){{
 let args=std::env::args().collect::<Vec<_>>();
 let (host,grants)=if {pure}{{(rava_host::Host::memory(),vec![])}}else if let Some(adapter)=args[5].strip_prefix("adapter:"){{
   let (adapter,policy)=adapter.split_once(':').unwrap_or((adapter,"complete"));
   let port:u16=if args[1]!="0"{{args[1].parse().unwrap()}}else{{args[2].parse().unwrap()}};
   service_host::configured_adapter_host(adapter,port,std::path::Path::new(&args[3]),policy,2_000_000,Duration::from_secs(2))
 }}else{{service_host::configured_host(args[1].parse().unwrap(),args[2].parse().unwrap(),std::path::Path::new(&args[3]),args[4]=="workflow",&args[5],2_000_000,Duration::from_secs(2))}};
 rava_runtime::install_native_host(host,grants).unwrap();
}}
unsafe extern "C" {{fn rava_program_main()->i32;}}
fn main(){{std::process::exit(unsafe{{rava_program_main()}});}}
"#
    );
    let file = f.0.join("embed.rs");
    fs::write(&file, wrapper).unwrap();
    let exe = std::env::current_exe().unwrap();
    let deps = exe.parent().unwrap();
    let fingerprint_root = deps.parent().unwrap().join(".fingerprint");
    let test_id = exe
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .rsplit_once('-')
        .unwrap()
        .1;
    let fingerprint: Value = serde_json::from_slice(
        &fs::read(fingerprint_root.join(format!(
            "rava-cli-{test_id}/test-integration-test-intelligence.json"
        )))
        .unwrap(),
    )
    .unwrap();
    let lib = |name: &str| {
        let expected = fingerprint["deps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d[1].as_str() == Some(name))
            .unwrap()[3]
            .as_u64()
            .unwrap();
        let package = name.replace('_', "-");
        let mut matches = vec![];
        for entry in fs::read_dir(&fingerprint_root)
            .unwrap()
            .filter_map(Result::ok)
        {
            let folder = entry.path();
            let folder_name = entry.file_name();
            let folder_name = folder_name.to_string_lossy();
            if !folder_name.starts_with(&format!("{package}-"))
                && !folder_name.starts_with(&format!("{name}-"))
            {
                continue;
            }
            let digest_path = folder.join(format!("lib-{name}"));
            let Ok(digest) = fs::read_to_string(digest_path) else {
                continue;
            };
            let Ok(value) = u64::from_str_radix(digest.trim(), 16) else {
                continue;
            };
            if value.swap_bytes() != expected {
                continue;
            }
            let suffix = folder_name.rsplit_once('-').unwrap().1;
            let path = deps.join(format!("lib{name}-{suffix}.rlib"));
            if path.is_file() {
                matches.push(path);
            }
        }
        assert_eq!(
            matches.len(),
            1,
            "exact linked dependency {name}: {matches:?}"
        );
        matches.pop().unwrap()
    };
    let output = f.0.join("native");
    let mut command = Command::new("rustc");
    command
        .args([
            "--edition=2024",
            "-C",
            "debuginfo=0",
            "-A",
            "dead_code",
            "-A",
            "unused_imports",
        ])
        .arg(&file)
        .arg("-L")
        .arg(format!("dependency={}", deps.display()));
    for name in [
        "rava_runtime",
        "rava_host",
        "rava_services",
        "serde_json",
        "rustls",
    ] {
        command
            .arg("--extern")
            .arg(format!("{name}={}", lib(name).display()));
    }
    command
        .arg("-C")
        .arg(format!("link-arg={}", object.display()))
        .arg("-o")
        .arg(&output);
    checked(command.output().unwrap());
    fs::create_dir(f.0.join("relocated")).unwrap();
    let relocated = f.0.join("relocated/program");
    fs::rename(output, &relocated).unwrap();
    relocated
}
fn execute_native(
    binary: &std::path::Path,
    f: &Fixture,
    sp: u16,
    tp: u16,
    workflow: bool,
    policy: &str,
) -> String {
    checked(
        Command::new(binary)
            .args([
                sp.to_string(),
                tp.to_string(),
                f.0.display().to_string(),
                if workflow { "workflow" } else { "single" }.into(),
                policy.into(),
            ])
            .current_dir(binary.parent().unwrap())
            .env_remove("RAVA_LOCAL_TEST_CREDENTIAL")
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap(),
    )
}
fn both(
    f: &Fixture,
    p: &rava_core::VerifiedProgram,
    binary: &std::path::Path,
    speech: Option<Reply>,
    text: Option<Reply>,
    workflow: bool,
    policy: &str,
) -> String {
    let s = speech.map(|r| Server::new(vec![r.clone(), r]));
    let t = text.map(|r| Server::new(vec![r.clone(), r]));
    let sp = s.as_ref().map_or(0, |s| s.port);
    let tp = t.as_ref().map_or(0, |s| s.port);
    let (host, grants) = configured_host(
        sp,
        tp,
        &f.0,
        workflow,
        policy,
        2_000_000,
        Duration::from_secs(2),
    );
    let before = fs::read(f.0.join("report.txt")).ok();
    let reference = rava_reference::execute_with_host(p, Default::default(), host, grants)
        .unwrap()
        .output;
    let saved = fs::read(f.0.join("report.txt")).ok();
    if workflow && before.is_none() && saved.is_some() {
        fs::remove_file(f.0.join("report.txt")).unwrap();
    }
    let result = execute_native(binary, f, sp, tp, workflow, policy);
    assert_eq!(result, reference);
    if workflow {
        assert_eq!(fs::read(f.0.join("report.txt")).ok(), saved);
        if let Some(before) = before {
            assert_eq!(fs::read(f.0.join("report.txt")).unwrap(), before);
        }
    }
    for server in [&s, &t].into_iter().flatten() {
        assert_eq!(server.count(), 2);
        for request in server.requests.lock().unwrap().iter() {
            let header_end = request.windows(4).position(|b| b == b"\r\n\r\n").unwrap();
            let h = String::from_utf8_lossy(&request[..header_end]);
            assert!(h.contains("Bearer synthetic-service-key"));
            assert!(
                !String::from_utf8_lossy(&request[header_end + 4..])
                    .contains("synthetic-service-key")
            );
        }
    }
    result
}
#[test]
fn speech_and_summary_native_reference_over_local_https() {
    for (source_text, speech) in [(SUMMARY, false), (SPEECH, true)] {
        let f = Fixture::new();
        let p = program(source_text);
        let bin = native(&f, &p);
        let cases = if speech {
            vec![
                Reply::json(speech_body()),
                {
                    let mut r = Reply::json(speech_body());
                    r.extra_length = 7;
                    r
                },
                Reply::json(json!({"text":"missing segments"})),
            ]
        } else {
            vec![
                Reply::json(summary_body(true, "completed")),
                Reply::json(summary_body(false, "incomplete")),
                Reply::json(json!({"object":"wrong"})),
            ]
        };
        for (i, reply) in cases.into_iter().enumerate() {
            let output = both(
                &f,
                &p,
                &bin,
                if speech { Some(reply.clone()) } else { None },
                if speech { None } else { Some(reply) },
                false,
                "complete",
            );
            assert!(
                output.starts_with(if i == 0 { "perfect(" } else { "imperfect(" }),
                "{output}"
            );
            if i == 1 {
                assert!(output.contains("Incomplete"));
            }
            if i == 2 {
                assert!(output.contains("InvalidResponse"));
            }
        }
    }
}
#[test]
fn http_situations_and_retry_advice_native_reference() {
    let f = Fixture::new();
    let p = program(SUMMARY);
    let bin = native(&f, &p);
    for (status, expected) in [
        (401, "InvalidCredential"),
        (403, "Denied"),
        (429, "RateLimited"),
        (503, "Unavailable"),
    ] {
        let mut reply = Reply::json(json!({"error":{"code":"fixture"}}));
        reply.status = status;
        reply.headers.push_str("Retry-After: 3\r\n");
        let result = both(&f, &p, &bin, None, Some(reply), false, "complete");
        assert!(result.contains(expected), "{result}");
    }
}
#[test]
fn malformed_json_and_partial_transport_native_reference() {
    let f = Fixture::new();
    let p = program(SUMMARY);
    let bin = native(&f, &p);
    for bytes in [
        b"{\"object\":\"response\",\"object\":\"response\"}".to_vec(),
        vec![0xff, 0xfe],
        b"{".to_vec(),
    ] {
        let mut reply = Reply::json(json!({}));
        reply.body = bytes;
        let result = both(&f, &p, &bin, None, Some(reply), false, "complete");
        assert!(result.contains("InvalidResponse"));
    }
    let mut reply = Reply::json(summary_body(true, "completed"));
    reply.extra_length = 5;
    let result = both(&f, &p, &bin, None, Some(reply), false, "complete");
    assert!(result.contains("Incomplete"));
    assert!(result.contains("Truncated"));
    assert!(result.contains("Resumo da reunião."));
}
#[test]
fn pure_effects_wrong_handle_types_and_result_consumption() {
    for text in [
        SUMMARY.replace(" requires [Network]", ""),
        SUMMARY.replace("using: provider", "using: grant"),
        SUMMARY.replace(
            "return call summarize text",
            "let ignored be call summarize text",
        ) + "  return imperfect with TextServiceIssue.Denied\n",
    ] {
        assert!(rava_compiler::compile(&source(&text)).is_err(), "{text}");
    }
}
#[test]
fn host_cancellation_deadline_and_limits_have_one_attempt() {
    let f = Fixture::new();
    let mut reply = Reply::json(summary_body(true, "completed"));
    reply.before = Duration::from_millis(1000);
    let s = Server::new(vec![reply]);
    let (host, grants) = configured_host(
        0,
        s.port,
        &f.0,
        false,
        "complete",
        2_000_000,
        Duration::from_millis(500),
    );
    let provider = host
        .configure_provider(grants[0], rava_host::providers::ServiceKind::Text)
        .unwrap();
    let result = host.summarize_text(
        provider,
        "notes",
        "pt",
        Default::default(),
        Default::default(),
    );
    assert!(
        matches!(result, Err(TextServiceIssue::DeadlineExceeded(_))),
        "{result:?}"
    );
    assert_eq!(s.count(), 1);
    let cancel = rava_host::transport::Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        host.summarize_text(provider, "notes", "pt", Default::default(), cancel),
        Err(TextServiceIssue::Cancelled(CommitState::NotSubmitted))
    ));
    assert_eq!(s.count(), 1);
    let limits = ServiceLimits {
        request_bytes: 1,
        ..Default::default()
    };
    assert!(matches!(
        host.summarize_text(provider, "notes", "pt", limits, Default::default()),
        Err(TextServiceIssue::Other(_))
    ));
    assert_eq!(s.count(), 1);
    assert_eq!(host.active_provider_requests(), 0);
}
#[test]
fn opaque_native_embedding_requires_initialization() {
    assert!(rava_runtime::install_native_host(rava_host::Host::memory(), vec![]).is_err());
}
fn meeting_program() -> String {
    let canonical = include_str!("../../../docs/spec/v0.1/examples/12-audio-to-persistence.rava");
    format!(
        "{canonical}\n{}",
        r#"def main(input reader of FileRead, speech speech_grant of ProviderGrant, language text_grant of ProviderGrant, output writer of FileWrite) ret String requires [FileRead, FileWrite, Network] =
  let speech be when call configure speech(using: speech_grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return "speech configuration failed"
  let language be when call configure text(using: text_grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return "text configuration failed"
  let input be when call path(value: "input.wav")
    is perfect with value then
      yield value
    is imperfect with issue then
      return "input path failed"
  let destination be when call path(value: "report.txt")
    is perfect with value then
      yield value
    is imperfect with issue then
      return "output path failed"
  let bytes be when call read file(from: input, using: reader)
    is perfect with value then
      yield value
    is imperfect with issue then
      return "read failed"
  let audio be when call decode audio(from: bytes)
    is perfect with value then
      yield value
    is imperfect with issue then
      return "decode failed"
  return when call prepare meeting report(from: audio, using: speech, through: language, to: destination, via: writer)
    is perfect with result then
      yield call plain text(from: result.summary.content)
    is imperfect with issue then
      yield when issue
        is MeetingIssue.NotSaved with result then
          let transcript be call plain text(from: result.transcript.content)
          let summary be call plain text(from: result.summary.content)
          yield call concatenate(left: "NotSaved: ", right: call concatenate(left: transcript, right: call concatenate(left: " / ", right: summary)))
        otherwise
          yield "service failed"
"#
    )
}
#[test]
fn canonical_meeting_report_saves_and_retains_analysis_on_save_failure() {
    let f = Fixture::new();
    let p = program(&meeting_program());
    let bin = native(&f, &p);
    let saved = both(
        &f,
        &p,
        &bin,
        Some(Reply::json(speech_body())),
        Some(Reply::json(summary_body(true, "completed"))),
        true,
        "complete",
    );
    assert_eq!(saved, "Resumo da reunião.\n");
    assert_eq!(
        fs::read_to_string(f.0.join("report.txt")).unwrap(),
        "Resumo da reunião."
    );
    let failed = both(
        &f,
        &p,
        &bin,
        Some(Reply::json(speech_body())),
        Some(Reply::json(summary_body(true, "completed"))),
        true,
        "complete",
    );
    assert_eq!(failed, "NotSaved: Olá mundo / Resumo da reunião.\n");
}
#[test]
fn repeated_service_results_release_temporary_graphs() {
    let source = r#"def main(using grant of ProviderGrant) ret Int requires [Network] =
  let provider be when call configure text(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return -2
  return repeat with state be 0
    when state
      is 32 then
        finish with state
      otherwise
        when call summarize text(from: text"Notes", using: provider)
          is perfect with result then
            next with state + 1
          is imperfect with issue then
            finish with -1
"#;
    let f = Fixture::new();
    let p = program(source);
    let bin = native(&f, &p);
    let server = Server::new(vec![Reply::json(summary_body(true, "completed")); 64]);
    let (host, grants) = configured_host(
        0,
        server.port,
        &f.0,
        false,
        "complete",
        2_000_000,
        Duration::from_secs(2),
    );
    let config = rava_reference::Config {
        heap_bytes: 1_048_576,
        runtime: rava_runtime::Limits {
            values: 512,
            frames: 8,
            ..Default::default()
        },
        ..Default::default()
    };
    let result = rava_reference::execute_with_host(&p, config, host, grants).unwrap();
    assert_eq!(result.output, "32\n");
    assert!(result.statistics.maximum_live_values < 512);
    let native_result = checked(
        Command::new(bin)
            .args([
                "0".into(),
                server.port.to_string(),
                f.0.display().to_string(),
                "single".into(),
                "complete".into(),
            ])
            .env("RAVA_MAX_HEAP_BYTES", "1048576")
            .env("RAVA_MAX_VALUES", "512")
            .env("RAVA_MAX_FRAMES", "8")
            .output()
            .unwrap(),
    );
    assert_eq!(native_result, "32\n");
    assert_eq!(server.count(), 64);
}
#[test]
fn cancellation_after_submission_and_response_limits_preserve_cleanup() {
    let f = Fixture::new();
    let mut reply = Reply::json(summary_body(true, "completed"));
    reply.before = Duration::from_secs(1);
    let s = Server::new(vec![reply]);
    let (host, grants) = configured_host(
        0,
        s.port,
        &f.0,
        false,
        "complete",
        2_000_000,
        Duration::from_secs(3),
    );
    let provider = host
        .configure_provider(grants[0], rava_host::providers::ServiceKind::Text)
        .unwrap();
    let cancellation = rava_host::transport::Cancellation::default();
    let cancel = cancellation.clone();
    let observed = s.requests.clone();
    let join = std::thread::spawn(move || {
        let limit = std::time::Instant::now() + Duration::from_secs(2);
        while observed.lock().unwrap().is_empty() && std::time::Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(2));
        }
        cancel.cancel();
    });
    let result = host.summarize_text(provider, "notes", "pt", Default::default(), cancellation);
    join.join().unwrap();
    assert!(matches!(
        result,
        Err(TextServiceIssue::Cancelled(CommitState::Unknown))
    ));
    assert_eq!(s.count(), 1);
    assert_eq!(host.active_provider_requests(), 0);
    let s = Server::new(vec![Reply::json(summary_body(true, "completed"))]);
    let (host, grants) = configured_host(
        0,
        s.port,
        &f.0,
        false,
        "complete",
        2_000_000,
        Duration::from_secs(2),
    );
    let provider = host
        .configure_provider(grants[0], rava_host::providers::ServiceKind::Text)
        .unwrap();
    let result = host.summarize_text(
        provider,
        "notes",
        "pt",
        ServiceLimits {
            response_bytes: 1,
            ..Default::default()
        },
        Default::default(),
    );
    assert!(matches!(result,Err(TextServiceIssue::Other(d))if d.code=="service_response_limit"));
    assert_eq!(s.count(), 1);
    assert_eq!(host.active_provider_requests(), 0);
    host.provider_revoker(grants[0]).unwrap().revoke();
    assert!(matches!(
        host.summarize_text(
            provider,
            "notes",
            "pt",
            Default::default(),
            Default::default()
        ),
        Err(TextServiceIssue::Denied)
    ));
    assert_eq!(s.count(), 1);
}

#[test]
fn result_metadata_and_structured_markup_are_available_in_source() {
    let text = r#"def main(using grant of ProviderGrant) ret Bool requires [Network] =
  let provider be when call configure text(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  return when call summarize text(from: text"Notes", using: provider)
    is perfect with result then
      let content be call plain text(from: result.content)
      let rendered be call render html(value: html"""<article><p>${content}</p></article>""")
      let confidence_absent be when result.confidence
        is absent then
          yield true
        is present with value then
          yield false
      let request_valid be when result.provenance.request_identity
        is present with value then
          yield value is "local-request"
        is absent then
          yield false
      yield result.content.language is "pt" and result.coverage.complete and result.coverage.references is ["unit:0"] and result.provenance.adapter is "openai-text" and confidence_absent and request_valid and rendered is "<article><p>Resumo da reunião.</p></article>"
    is imperfect with issue then
      yield false
"#;
    let f = Fixture::new();
    let p = program(text);
    let bin = native(&f, &p);
    assert_eq!(
        both(
            &f,
            &p,
            &bin,
            None,
            Some(Reply::json(summary_body(true, "completed"))),
            false,
            "complete"
        ),
        "true\n"
    );
}
#[test]
fn documented_service_programs_execute_against_injected_local_authority() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/services");
    for (name, speech, summary, workflow) in [
        ("transcribe", true, false, false),
        ("summarize", false, true, false),
        ("meeting", true, true, true),
    ] {
        let f = Fixture::new();
        let source = fs::read_to_string(root.join(format!("{name}.rava"))).unwrap();
        let p = program(&source);
        let bin = native(&f, &p);
        let output = both(
            &f,
            &p,
            &bin,
            speech.then(|| Reply::json(speech_body())),
            summary.then(|| Reply::json(summary_body(true, "completed"))),
            workflow,
            "complete",
        );
        assert!(output.starts_with("perfect("), "{name}: {output}");
        let manifest = root.join(format!("{name}.toml"));
        checked(
            Command::new(env!("CARGO_BIN_EXE_rava"))
                .args(["check", "--manifest"])
                .arg(manifest)
                .env_remove("RAVA_OPENAI_KEY")
                .output()
                .unwrap(),
        );
    }
}

fn vendor_summary(adapter: &str, partial: bool) -> Value {
    let content=json!({"language":"pt","paragraphs":["Resumo da reunião."],"references":["unit:0"],"complete":true}).to_string();
    match adapter {
        "anthropic-text" => {
            json!({"type":"message","id":"reply-1","model":"fixture-model","role":"assistant","stop_reason":if partial{"max_tokens"}else{"end_turn"},"content":[{"type":"text","text":content}]})
        }
        "gemini-text" => {
            json!({"modelVersion":"fixture-model","responseId":"reply-1","candidates":[{"finishReason":if partial{"MAX_TOKENS"}else{"STOP"},"content":{"role":"model","parts":[{"text":content}]}}]})
        }
        _ => {
            json!({"object":"chat.completion","id":"reply-1","model":"fixture-model","choices":[{"index":0,"finish_reason":if partial{"length"}else{"stop"},"message":{"role":"assistant","content":content}}]})
        }
    }
}
fn vendor_speech(adapter: &str) -> Value {
    if adapter == "deepgram-speech" {
        json!({"metadata":{"request_id":"job-1","channels":1,"duration":0.256},"results":{"channels":[{"detected_language":"pt","alternatives":[{"transcript":"Olá mundo","confidence":0.9,"words":[]}]}],"utterances":[{"start":0,"end":0.25,"transcript":"Olá mundo","confidence":0.9,"speaker":0,"channel":0}]}})
    } else {
        json!({"id":"job-1","status":"completed","text":"Olá mundo","language_code":"pt","speech_model_used":"fixture-model","audio_duration":0,"confidence":0.9,"utterances":[{"start":0,"end":250,"speaker":"A","text":"Olá mundo","confidence":0.9}]})
    }
}
fn assembly_prefix() -> Vec<Reply> {
    vec![
        Reply::json(json!({"upload_url":"https://cdn.assemblyai.com/upload/fixture-id"})),
        Reply::json(json!({"id":"job-1","status":"queued"})),
    ]
}
fn adapter_both(
    f: &Fixture,
    p: &rava_core::VerifiedProgram,
    binary: &std::path::Path,
    adapter: &str,
    replies: Vec<Reply>,
) -> String {
    let expected = replies.len();
    let server = Server::new(
        replies
            .iter()
            .cloned()
            .chain(replies.iter().cloned())
            .collect(),
    );
    let (host, grants) = configured_adapter_host(
        adapter,
        server.port,
        &f.0,
        "complete",
        2_000_000,
        Duration::from_secs(2),
    );
    let reference = rava_reference::execute_with_host(p, Default::default(), host, grants)
        .unwrap()
        .output;
    let (sp, tp) = if adapter.ends_with("speech") {
        (server.port, 0)
    } else {
        (0, server.port)
    };
    let actual = execute_native(binary, f, sp, tp, false, &format!("adapter:{adapter}"));
    assert_eq!(actual, reference, "{adapter}");
    assert_eq!(server.count(), expected * 2, "{adapter}: request count");
    for (i, request) in server.requests.lock().unwrap().iter().enumerate() {
        let end = request.windows(4).position(|b| b == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
        let body = &request[end + 4..];
        let (auth, prefix) = match adapter {
            "assemblyai-speech" => ("authorization", ""),
            "deepgram-speech" => ("authorization", "token "),
            "anthropic-text" => ("x-api-key", ""),
            "gemini-text" => ("x-goog-api-key", ""),
            _ => ("authorization", "bearer "),
        };
        assert!(
            headers.contains(&format!("{auth}: {prefix}synthetic-service-key")),
            "{adapter}: {headers}"
        );
        assert!(!String::from_utf8_lossy(body).contains("synthetic-service-key"));
        if adapter == "anthropic-text" {
            assert!(headers.contains("anthropic-version: 2023-06-01"));
        }
        if adapter == "assemblyai-speech" {
            let stage = i % expected;
            let first = headers.lines().next().unwrap();
            if stage == 0 {
                assert_eq!(first, "post /v2/upload http/1.1");
                assert_eq!(
                    body,
                    include_bytes!("../../rava-media/tests/fixtures/tone.wav")
                );
            } else if stage == 1 {
                assert_eq!(first, "post /v2/transcript http/1.1");
                let v: Value = serde_json::from_slice(body).unwrap();
                assert_eq!(v["speech_models"], json!(["fixture-model"]));
            } else {
                assert_eq!(first, "get /v2/transcript/job-1 http/1.1");
                assert!(body.is_empty());
            }
        } else if adapter == "deepgram-speech" {
            assert!(headers.starts_with("post /v1/listen?model=fixture-model&language=pt"));
            assert_eq!(
                body,
                include_bytes!("../../rava-media/tests/fixtures/tone.wav")
            );
        } else {
            let route = match adapter {
                "xai-text" => "/v1/chat/completions",
                "groq-text" => "/openai/v1/chat/completions",
                "deepseek-text" => "/chat/completions",
                "anthropic-text" => "/v1/messages",
                "gemini-text" => "/v1beta/models/fixture-model:generatecontent",
                "openai-decisions" => "/v1/decisions",
                _ => unreachable!(),
            };
            assert!(headers.starts_with(&format!("post {route} http/1.1")));
            if adapter == "openai-decisions" {
                // The program's text reaches the provider exactly as written.
                let sent: Value = serde_json::from_slice(body).unwrap();
                assert_eq!(sent["model"], "fixture-model");
                assert_eq!(sent["questions"][0]["name"], "budget");
                assert_eq!(sent["questions"][1]["type"], "choice");
                assert!(sent.to_string().contains(DECISION_NOTES));
                let image_url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAACXBIWXMAAAABAAAAAQBPJcTWAAAAEElEQVR4nGP8w4AALAxEcQAz1AEKG5dMywAAAABJRU5ErkJggg==";
                assert_eq!(
                    sent["questions"][0]["instructions"][1]["image_url"],
                    image_url
                );
                assert_eq!(sent["input"][0]["content"][1]["image_url"], image_url);
                assert_eq!(sent["input"][0]["content"][2]["data"]["kind"], "fixture");
            }
        }
    }
    actual
}
#[test]
fn all_additional_text_providers_execute_native_and_reference() {
    let f = Fixture::new();
    let p = program(SUMMARY);
    let binary = native(&f, &p);
    for adapter in [
        "xai-text",
        "anthropic-text",
        "gemini-text",
        "groq-text",
        "deepseek-text",
    ] {
        let good = adapter_both(
            &f,
            &p,
            &binary,
            adapter,
            vec![Reply::json(vendor_summary(adapter, false))],
        );
        assert!(good.starts_with("perfect("));
        assert!(good.contains("Resumo da reunião."));
        let partial = adapter_both(
            &f,
            &p,
            &binary,
            adapter,
            vec![Reply::json(vendor_summary(adapter, true))],
        );
        assert!(partial.contains("Incomplete"));
        assert!(partial.contains("Resumo da reunião."));
        let malformed = adapter_both(
            &f,
            &p,
            &binary,
            adapter,
            vec![Reply::json(json!({"wrong":true}))],
        );
        assert!(malformed.contains("InvalidResponse"));
        let mut rate = Reply::json(json!({"error":{"code":"rate_limit"}}));
        rate.status = 429;
        rate.headers.push_str("Retry-After: 3\r\n");
        assert!(adapter_both(&f, &p, &binary, adapter, vec![rate]).contains("RateLimited"));
    }
}
#[test]
fn deepgram_speech_executes_exact_metadata_and_partial_response() {
    let f = Fixture::new();
    let p = program(SPEECH);
    let binary = native(&f, &p);
    let good = adapter_both(
        &f,
        &p,
        &binary,
        "deepgram-speech",
        vec![Reply::json(vendor_speech("deepgram-speech"))],
    );
    assert!(good.starts_with("perfect("));
    assert!(good.contains("Olá mundo"));
    assert!(good.contains("deepgram"));
    let mut partial = Reply::json(vendor_speech("deepgram-speech"));
    partial.extra_length = 7;
    let output = adapter_both(&f, &p, &binary, "deepgram-speech", vec![partial]);
    assert!(output.contains("Incomplete"));
    assert!(output.contains("Truncated"));
    assert!(output.contains("Acknowledged"));
    assert!(
        adapter_both(
            &f,
            &p,
            &binary,
            "deepgram-speech",
            vec![Reply::json(json!({"results":null}))]
        )
        .contains("InvalidResponse")
    );
}
#[test]
fn assembly_upload_submit_poll_and_pending_native_reference() {
    let f = Fixture::new();
    let p = program(SPEECH);
    let binary = native(&f, &p);
    let mut good = assembly_prefix();
    good.push(Reply::json(json!({"id":"job-1","status":"processing"})));
    good.push(Reply::json(vendor_speech("assemblyai-speech")));
    let result = adapter_both(&f, &p, &binary, "assemblyai-speech", good);
    assert!(result.starts_with("perfect("));
    assert!(result.contains("Olá mundo"));
    assert!(result.contains("assemblyai"));
    for (status, expected) in [(429, "RateLimited"), (503, "Unavailable")] {
        let mut replies = assembly_prefix();
        let mut error = Reply::json(json!({"error":"synthetic failure"}));
        error.status = status;
        error.headers.push_str("Retry-After: 5\r\n");
        replies.push(error);
        let result = adapter_both(&f, &p, &binary, "assemblyai-speech", replies);
        assert!(result.contains("Pending"));
        assert!(result.contains("job-1"));
        assert!(result.contains(expected));
    }
    let mut replies = assembly_prefix();
    replies.push(Reply::json(json!({"id":"foreign","status":"completed"})));
    let result = adapter_both(&f, &p, &binary, "assemblyai-speech", replies);
    assert!(result.contains("Pending"));
    assert!(result.contains("InvalidResponse"));
    let mut replies = assembly_prefix();
    let mut partial = Reply::json(vendor_speech("assemblyai-speech"));
    partial.extra_length = 3;
    replies.push(partial);
    let result = adapter_both(&f, &p, &binary, "assemblyai-speech", replies);
    assert!(result.contains("Incomplete"));
    assert!(result.contains("Acknowledged"));
}
#[test]
fn assembly_deadline_and_cancellation_keep_the_accepted_job() {
    for cancel_after in [false, true] {
        let f = Fixture::new();
        let mut replies = assembly_prefix();
        let mut delayed = Reply::json(json!({"id":"job-1","status":"processing"}));
        delayed.before = Duration::from_secs(2);
        replies.push(delayed);
        let server = Server::new(replies);
        let (host, grants) = configured_adapter_host(
            "assemblyai-speech",
            server.port,
            &f.0,
            "complete",
            2_000_000,
            Duration::from_millis(if cancel_after { 1500 } else { 300 }),
        );
        let provider = host
            .configure_provider(grants[1], rava_host::providers::ServiceKind::Speech)
            .unwrap();
        let audio = rava_media::decode(
            std::sync::Arc::from(
                include_bytes!("../../rava-media/tests/fixtures/tone.wav").as_slice(),
            ),
            &Default::default(),
        )
        .unwrap();
        let token = rava_host::transport::Cancellation::default();
        let join = if cancel_after {
            let token = token.clone();
            let observed = server.requests.clone();
            Some(std::thread::spawn(move || {
                let until = std::time::Instant::now() + Duration::from_secs(1);
                while observed.lock().unwrap().len() < 3 && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(2));
                }
                token.cancel();
            }))
        } else {
            None
        };
        let result = host.transcribe_audio(provider, &audio, Default::default(), token);
        if let Some(j) = join {
            j.join().unwrap();
        }
        let commitment = match result {
            Err(SpeechIssue::Cancelled(c)) if cancel_after => c,
            Err(SpeechIssue::DeadlineExceeded(c)) if !cancel_after => c,
            other => panic!("unexpected settlement: {other:?}"),
        };
        assert!(
            matches!(commitment,CommitState::Acknowledged(ref receipt)if receipt.identity=="job-1")
        );
        assert_eq!(server.count(), 3);
        assert_eq!(host.active_provider_requests(), 0);
    }
}
#[test]
fn assembly_upload_failure_does_not_submit_a_job() {
    let f = Fixture::new();
    let mut bad = Reply::json(json!({"error":"invalid credential"}));
    bad.status = 401;
    let server = Server::new(vec![bad]);
    let (host, grants) = configured_adapter_host(
        "assemblyai-speech",
        server.port,
        &f.0,
        "complete",
        2_000_000,
        Duration::from_secs(1),
    );
    let provider = host
        .configure_provider(grants[1], rava_host::providers::ServiceKind::Speech)
        .unwrap();
    let audio = rava_media::decode(
        std::sync::Arc::from(include_bytes!("../../rava-media/tests/fixtures/tone.wav").as_slice()),
        &Default::default(),
    )
    .unwrap();
    assert!(matches!(
        host.transcribe_audio(provider, &audio, Default::default(), Default::default()),
        Err(SpeechIssue::InvalidCredential)
    ));
    assert_eq!(server.count(), 1);
    assert_eq!(host.active_provider_requests(), 0);
}

#[test]
fn pending_transcription_is_inspectable_in_source_and_native_code() {
    let text = r#"def main() ret String =
  let issue be SpeechIssue.Pending with PendingTranscription {
    receipt: ServiceReceipt { identity: "accepted-job" },
    issue: PendingSpeechIssue.Unavailable
  }
  return when issue
    is SpeechIssue.Pending with pending then
      yield pending.receipt.identity
    otherwise
      yield "unexpected"
"#;
    let f = Fixture::new();
    let p = program(text);
    assert_eq!(
        rava_reference::execute(&p, Default::default())
            .unwrap()
            .output,
        "accepted-job\n"
    );
    let binary = native(&f, &p);
    let result = execute_native(&binary, &f, 0, 0, false, "complete");
    assert_eq!(result, "accepted-job\n");
}
#[test]
fn decisions_execute_native_and_reference_over_local_https() {
    let f = Fixture::new();
    let hex = include_bytes!("../../rava-media/tests/fixtures/images/square.png")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let p = library_program(&f, &DECISIONS.replace("$IMAGE_HEX", &hex));
    let binary = native(&f, &p);
    let decide = |replies: Vec<Reply>| adapter_both(&f, &p, &binary, "openai-decisions", replies);
    let choice = json!({"type": "choice", "name": "first_step", "choice": "routes", "probabilities": [{"value": "routes", "probability": 0.75}, {"value": "budget", "probability": 0.25}], "confidence": 0.75});
    let good = decide(vec![Reply::json(
        json!({"model": "fixture-model", "answers": [
        {"type": "predicate", "name": "budget", "probability": 0.92},
        choice
    ], "usage": {"input_tokens": 40}}),
    )]);
    assert!(good.starts_with("perfect("), "{good}");
    assert!(good.contains("budget 0.92, first routes"), "{good}");
    // A declined question is its own answer; the rest of the call still succeeds.
    let declined = decide(vec![Reply::json(
        json!({"model": "fixture-model", "answers": [
            {"type": "refusal", "name": "budget"},
            choice
        ]}),
    )]);
    assert!(declined.contains("budget 0, first routes"), "{declined}");
    let unknown = decide(vec![Reply::json(json!({"answers": [
        {"type": "choice", "name": "first_step", "choice": "flyers", "probabilities": [], "confidence": 1.0}
    ]}))]);
    assert!(unknown.contains("InvalidResponse"), "{unknown}");
    let mut rate =
        Reply::json(json!({"error": {"code": "rate_limit_exceeded", "type": "requests"}}));
    rate.status = 429;
    rate.headers.push_str("Retry-After: 3\r\n");
    assert!(decide(vec![rate]).contains("RateLimited"));
    let mut quota = Reply::json(
        json!({"error": {"message": "You have no credits remaining.", "type": "insufficient_quota", "code": "credit_balance_exhausted"}}),
    );
    quota.status = 429;
    assert!(decide(vec![quota]).contains("QuotaExhausted"));
}

#[test]
fn complete_and_damaged_images_agree_on_both_engines() {
    let cases: &[&[u8]] = &[
        include_bytes!("../../rava-media/tests/fixtures/images/square.png"),
        include_bytes!("../../rava-media/tests/fixtures/images/square.jpg"),
        include_bytes!("../../rava-media/tests/fixtures/images/square.gif"),
        include_bytes!("../../rava-media/tests/fixtures/images/square.webp"),
    ];
    let mut expressions = Vec::new();
    for bytes in cases {
        let hex = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let truncated = &hex[..hex.len() - 2];
        expressions.push(format!("    call image status(hex: \"{hex}\")"));
        expressions.push(format!("    call image status(hex: \"{truncated}\")"));
    }
    let text = format!(
        r#"import Rava.Decisions as Decisions
import Rava.Binary as Binary
def image status(hex of String) ret String =
  let bytes be (call Binary.decode hex(from: hex))? otherwise call encode utf8(from: "")
  return when call Decisions.decode image(from: bytes)
    is perfect with _ then yield "accepted"
    is imperfect with issue then
      yield when issue
        is Decisions.ImageIssue.Damaged then yield "damaged"
        is Decisions.ImageIssue.TooLarge then yield "too large"
        is Decisions.ImageIssue.UnsupportedFormat then yield "unsupported"
def main() ret List of String =
  return [
{}
  ]
"#,
        expressions.join(",\n")
    );
    let f = Fixture::new();
    let p = library_program(&f, &text);
    let expected = format!(
        "[{}]\n",
        ["\"accepted\"", "\"damaged\""]
            .repeat(cases.len())
            .join(", ")
    );
    assert_eq!(
        rava_reference::execute(&p, Default::default())
            .unwrap()
            .output,
        expected
    );
    let binary = native(&f, &p);
    assert_eq!(
        execute_native(&binary, &f, 0, 0, false, "complete"),
        expected
    );
    let low = rava_reference::Config {
        images: rava_reference::ImageLimits {
            pixels: 15,
            ..Default::default()
        },
        ..Default::default()
    };
    let refused = rava_reference::execute(&p, low).unwrap().output;
    let statuses: Vec<String> = serde_json::from_str(&refused).unwrap();
    assert_eq!(statuses.len(), cases.len() * 2);
    for pair in statuses.chunks_exact(2) {
        assert_eq!(pair[0], "too large");
        // A malformed container can be refused before its dimensions are read.
        assert!(matches!(pair[1].as_str(), "damaged" | "too large"));
    }
    let run_with = |pixels: &str| {
        checked(
            Command::new(&binary)
                .args(["0", "0", f.0.to_str().unwrap(), "single", "complete"])
                .env("RAVA_MAX_IMAGE_PIXELS", pixels)
                .env_remove("RAVA_LOCAL_TEST_CREDENTIAL")
                .env("PATH", "/usr/bin:/bin")
                .output()
                .unwrap(),
        )
    };
    assert_eq!(run_with("15"), refused);
    assert_eq!(run_with("32"), expected);
}

#[test]
fn decisions_refuse_aggregate_image_requests_before_provider_traffic() {
    let fixture = Fixture::new();
    let server = Server::new(vec![]);
    let (host, grants) = configured_adapter_host(
        "openai-decisions",
        server.port,
        &fixture.0,
        "complete",
        2_000_000,
        Duration::from_secs(2),
    );
    let provider = host
        .configure_provider(grants[0], rava_host::providers::ServiceKind::Decision)
        .unwrap();
    let image = rava_media::images::decode_image(
        std::sync::Arc::from(
            include_bytes!("../../rava-media/tests/fixtures/images/square.png").as_slice(),
        ),
        &Default::default(),
    )
    .unwrap();
    let question = DecisionQuestion::Predicate {
        name: "car".into(),
        ask: "Is there a car?".into(),
        image: Some(image.clone()),
    };
    for limits in [
        ServiceLimits {
            request_bytes: 64,
            ..Default::default()
        },
        ServiceLimits {
            scratch_bytes: 1024,
            ..Default::default()
        },
    ] {
        let result = host.decide(
            provider,
            std::slice::from_ref(&question),
            &[DecisionEvidence::Picture(image.clone())],
            limits,
            Default::default(),
        );
        assert!(matches!(result, Err(DecisionIssue::Other(_))), "{result:?}");
        assert_eq!(server.count(), 0);
        assert_eq!(host.active_provider_requests(), 0);
    }
}

#[test]
fn summary_module_controls_and_defaults_reach_https_on_both_engines() {
    for (arguments, expected_target, expected_style, focus) in [
        ("", Some("120"), "focused", ""),
        (
            ", style: SummaryStyle.Detailed, length: SummaryLength.Words with 37, focus: \"Owners and dates\"",
            Some("37"),
            "detailed",
            "Owners and dates",
        ),
        (", length: SummaryLength.Automatic", None, "focused", ""),
    ] {
        let f = Fixture::new();
        let source = format!(
            "import Rava.Summary as Summaries\n{}",
            SUMMARY
                .replace("call summarize text", "call Summaries.summarize")
                .replace(
                    "from: text\"Meeting notes.\", using: provider)",
                    &format!("from: text\"Meeting notes.\", using: provider{arguments})")
                )
        );
        let p = library_program(&f, &source);
        let bin = native(&f, &p);
        let long = "Retained material. ".repeat(140);
        let mut reply = summary_body(true, "completed");
        let mut content: Value =
            serde_json::from_str(reply["output"][0]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        content["paragraphs"] = json!([long]);
        reply["output"][0]["content"][0]["text"] = content.to_string().into();
        let server = Server::new(vec![Reply::json(reply.clone()), Reply::json(reply)]);
        let (host, grants) = configured_host(
            0,
            server.port,
            &f.0,
            false,
            "complete",
            2_000_000,
            Duration::from_secs(2),
        );
        let reference = rava_reference::execute_with_host(&p, Default::default(), host, grants)
            .unwrap()
            .output;
        let native = execute_native(&bin, &f, 0, server.port, false, "complete");
        assert_eq!(reference, native);
        assert!(reference.starts_with("perfect("), "{reference}");
        assert!(reference.contains(&long), "{reference}");
        assert_eq!(server.count(), 2);
        for request in server.requests.lock().unwrap().iter() {
            let offset = request.windows(4).position(|b| b == b"\r\n\r\n").unwrap() + 4;
            let body: Value = serde_json::from_slice(&request[offset..]).unwrap();
            let instructions = body["instructions"].as_str().unwrap();
            assert!(instructions.contains(&format!("{expected_style} narrative")));
            if let Some(target) = expected_target {
                assert!(instructions.contains(&format!("Target {target} words")));
            } else {
                assert!(!instructions.contains("Target "));
            }
            assert!(instructions.contains(focus));
            assert_eq!(body["tools"], json!([]));
        }
    }
}

#[test]
fn zero_summary_target_is_typed_before_transport_on_both_engines() {
    let f = Fixture::new();
    let source = format!(
        "import Rava.Summary as Summaries\n{}",
        SUMMARY
            .replace("call summarize text", "call Summaries.summarize")
            .replace(
                "from: text\"Meeting notes.\", using: provider)",
                "from: text\"Meeting notes.\", using: provider, length: SummaryLength.Words with 0)"
            )
    );
    let p = library_program(&f, &source);
    let bin = native(&f, &p);
    let server = Server::new(vec![]);
    let (host, grants) = configured_host(
        0,
        server.port,
        &f.0,
        false,
        "complete",
        2_000_000,
        Duration::from_secs(2),
    );
    let reference = rava_reference::execute_with_host(&p, Default::default(), host, grants)
        .unwrap()
        .output;
    assert_eq!(
        reference,
        execute_native(&bin, &f, 0, server.port, false, "complete")
    );
    assert!(reference.starts_with("imperfect("));
    assert!(reference.contains("invalid_summary_length"));
    assert_eq!(server.count(), 0);
}
