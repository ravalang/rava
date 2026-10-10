#[path = "support/task_evidence.rs"]
mod task_evidence;
#[allow(dead_code)]
#[path = "support/task_host.rs"]
mod task_host;
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use task_host::service_host;
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "rava-task-services-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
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
fn program(source: &str) -> rava_core::VerifiedProgram {
    let source = rava_source::SourceStore::default()
        .add("task-service.rava", source.as_bytes(), Default::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap_or_else(|e| panic!("{e:?}"))
}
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
    let support = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support/task_host.rs");
    let wrapper = format!(
        r#"#[path={support:?}] mod task_host;
static CONTROL:std::sync::Mutex<Option<task_host::Control>>=std::sync::Mutex::new(None);
#[unsafe(no_mangle)]pub extern "C" fn fixture_install(){{
 let path=std::env::args().nth(1).unwrap();
 let config:serde_json::Value=serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
 let (host,grants,control)=task_host::configured(&config);
 *CONTROL.lock().unwrap()=Some(control);
 rava_runtime::install_native_host(host,grants).unwrap();
}}
unsafe extern "C"{{fn rava_program_main()->i32;}}
fn main(){{let result=unsafe{{rava_program_main()}};drop(CONTROL.lock().unwrap().take());std::process::exit(result);}}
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
            "rava-cli-{test_id}/test-integration-test-task_services.json"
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
const EFFECTS: &str = "FileRead,FileWrite,Network,Clock,Random,Console,State,Task";
fn summary() -> service_host::Reply {
    let content = json!({"language":"pt","paragraphs":["Conteúdo preservado."],"references":["unit:0"],"complete":true});
    service_host::Reply::json(
        json!({"object":"response","id":"summary-1","model":"fixture-model","status":"completed","error":null,"incomplete_details":null,"output":[{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":content.to_string()}]}]}),
    )
}
fn execute(
    source: &str,
    native_mode: bool,
    settings: &Value,
    root: &Fixture,
    binary: &std::path::Path,
) -> String {
    let output = if native_mode {
        let path = root.0.join("host.json");
        fs::write(&path, settings.to_string()).unwrap();
        checked(
            Command::new(binary)
                .arg(path)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .current_dir(binary.parent().unwrap())
                .output()
                .unwrap(),
        )
    } else {
        let (host, grants, control) = task_host::configured(settings);
        let result =
            rava_reference::execute_with_host(&program(source), Default::default(), host, grants)
                .unwrap();
        drop(control);
        result.output
    };
    task_evidence::record(
        source,
        if native_mode {
            "native-relocated"
        } else {
            "reference"
        },
        output.as_bytes(),
    );
    output
}
#[test]
fn shared_provider_requests_overlap_and_parent_handle_survives() {
    let source = format!(
        r#"def main(provider grant of ProviderGrant, using workers of TaskAuthority) ret Bool requires [{EFFECTS}] =
  let provider be when call configure text(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  let work be function() ret Outcome of Summary because TextServiceIssue requires [Network] =
    return call summarize text(from: text"Relatório de tarefas.", using: provider)
  let results be call run tasks(in: [work,work,work], maximum: 3, using: workers)
  let batch_ok be when results
    is perfect with values then
      yield call size(of: values) is 3
    is imperfect with issue then
      yield false
  return when call summarize text(from: text"Relatório de tarefas.", using: provider)
    is perfect with summary then
      yield batch_ok and call plain text(from: summary.content) is "Conteúdo preservado."
    is imperfect with issue then
      yield false
"#
    );
    let root = Fixture::new();
    let binary = native(&root, &program(&source));
    for native_mode in [false, true] {
        let mut slow = summary();
        slow.before = Duration::from_secs(2);
        let server = service_host::Server::new(vec![slow.clone(), slow.clone(), slow, summary()]);
        let requests = server.requests.clone();
        let responses = server.responses.clone();
        let observer = std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(8);
            loop {
                if requests.lock().unwrap().len() >= 3 {
                    return *responses.lock().unwrap() == 0;
                }
                if Instant::now() > until {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let output = execute(
            &source,
            native_mode,
            &json!({"port":server.port}),
            &root,
            &binary,
        );
        assert_eq!(output, "true\n");
        assert!(observer.join().unwrap(), "requests were serialized");
        assert_eq!(server.count(), 4);
        for request in server.requests.lock().unwrap().iter() {
            assert!(String::from_utf8_lossy(request).contains("synthetic-service-key"));
        }
    }
}
#[test]
fn cancellation_settles_typed_service_outcomes_and_unstarted_indices() {
    let source = format!(
        r#"def main(provider grant of ProviderGrant, using workers of TaskAuthority) ret Bool requires [{EFFECTS}] =
  let provider be when call configure text(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  let work be function() ret Outcome of Summary because TextServiceIssue requires [Network] =
    return call summarize text(from: text"Relatório de tarefas.", using: provider)
  return when call run tasks(in: [work,work,work,work], maximum: 2, using: workers)
    is perfect with values then
      yield false
    is imperfect with issue then
      yield when issue
        is TaskIssue.Cancelled with partial then
          yield call size(of: partial.settled) is 2 and call size(of: partial.unstarted) is 2 and call size(of: partial.interrupted) is 0
        otherwise
          yield false
"#
    );
    let root = Fixture::new();
    let binary = native(&root, &program(&source));
    for native_mode in [false, true] {
        let mut slow = summary();
        slow.before = Duration::from_secs(5);
        let server = service_host::Server::new(vec![slow.clone(), slow]);
        let marker = root.0.join(format!("cancel-{native_mode}"));
        let path = marker.clone();
        let requests = server.requests.clone();
        let trigger = std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(8);
            while requests.lock().unwrap().len() < 2 {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(1));
            }
            fs::write(path, "cancel").unwrap();
        });
        assert_eq!(
            execute(
                &source,
                native_mode,
                &json!({"port":server.port,"cancel":true,"marker":marker}),
                &root,
                &binary
            ),
            "true\n"
        );
        trigger.join().unwrap();
        assert_eq!(server.count(), 2);
    }
}
#[test]
fn cancellation_interrupts_native_loop_without_allocation_or_io() {
    let source = format!(
        r#"def main(using workers of TaskAuthority) ret Bool requires [{EFFECTS}] =
  let work be function() ret Outcome of Int because String =
    return repeat with state be 0
      when state
        is -1 then
          finish with perfect with 42
        otherwise
          next with state
  return when call run tasks(in: [work,work,work], maximum: 1, using: workers)
    is perfect with values then
      yield false
    is imperfect with issue then
      yield when issue
        is TaskIssue.Cancelled with partial then
          yield call size(of: partial.interrupted) is 1 and call size(of: partial.unstarted) is 2
        otherwise
          yield false
"#
    );
    let root = Fixture::new();
    let binary = native(&root, &program(&source));
    for native_mode in [false, true] {
        assert_eq!(
            execute(
                &source,
                native_mode,
                &json!({"cancel":true}),
                &root,
                &binary
            ),
            "true\n"
        );
    }
}

#[test]
fn cancellation_retains_partial_summary_and_acknowledged_request() {
    let source = format!(
        r#"def main(provider grant of ProviderGrant, using workers of TaskAuthority) ret Bool requires [{EFFECTS}] =
  let provider be when call configure text(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return false
  let work be function() ret Outcome of Summary because TextServiceIssue requires [Network] =
    return call summarize text(from: text"Relatório de tarefas.", using: provider)
  return when call run tasks(in: [work,work], maximum: 1, using: workers)
    is perfect with values then
      yield false
    is imperfect with issue then
      yield when issue
        is TaskIssue.Cancelled with partial then
          yield when partial.settled
            has first as first and rest as rest then
              yield when first.value
                is imperfect with reason then
                  yield when reason
                    is TextServiceIssue.Incomplete with unfinished then
                      yield call plain text(from: unfinished.content.content) is "Conteúdo preservado." and unfinished.reason is TerminationReason.Cancelled and call size(of: partial.unstarted) is 1
                    otherwise
                      yield false
                is perfect with summary then
                  yield false
            is empty then
              yield false
        otherwise
          yield false
"#
    );
    let root = Fixture::new();
    let binary = native(&root, &program(&source));
    for native_mode in [false, true] {
        let mut reply = summary();
        let mut body: Value = serde_json::from_slice(&reply.body).unwrap();
        body["status"] = json!("incomplete");
        body["incomplete_details"] = json!({"reason":"max_output_tokens"});
        let mut content: Value =
            serde_json::from_str(body["output"][0]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        content["complete"] = json!(false);
        body["output"][0]["content"][0]["text"] = json!(content.to_string());
        reply.body = body.to_string().into_bytes();
        reply.extra_length = 9;
        reply.after = Duration::from_secs(3);
        let server = service_host::Server::new(vec![reply]);
        let marker = root.0.join(format!("partial-{native_mode}"));
        let marker_copy = marker.clone();
        let responses = server.responses.clone();
        let trigger = std::thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(10);
            while *responses.lock().unwrap() == 0 {
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(2));
            }
            std::thread::sleep(Duration::from_millis(100));
            fs::write(marker_copy, "cancel").unwrap();
        });
        let output = execute(
            &source,
            native_mode,
            &json!({"port":server.port,"cancel":true,"marker":marker}),
            &root,
            &binary,
        );
        trigger.join().unwrap();
        assert_eq!(output, "true\n");
        assert_eq!(server.count(), 1);
    }
}

fn recording_batch(mode: &str) {
    const TRANSCRIPT: &str = "A equipa reviu os testes.";
    const SUMMARY: &str = "Conteúdo preservado.";
    const TEMPLATE: &str = include_str!("../../../examples/workflows/concurrent-recordings.rava");
    const CANONICAL: &str =
        include_str!("../../../docs/spec/v0.1/examples/12-audio-to-persistence.rava");
    assert!(TEMPLATE.starts_with(CANONICAL.trim_end()));
    assert!(matches!(mode, "none" | "collision" | "speech"));
    let source = TEMPLATE.replace(
        "let failure_mode be \"none\"",
        &format!("let failure_mode be {mode:?}"),
    );
    let root = Fixture::new();
    let binary = native(&root, &program(&source));
    for native_mode in [false, true] {
        let data = root.0.join(format!("recordings-{native_mode}"));
        fs::create_dir(&data).unwrap();
        let audio = include_bytes!("../../../examples/workflows/input/input.wav");
        fs::write(data.join("input.wav"), audio).unwrap();
        if mode == "collision" {
            fs::write(data.join("second.txt"), b"KEEP ORIGINAL").unwrap();
        }
        let mut speech = service_host::Reply::json(json!({
            "task":"transcribe", "text":TRANSCRIPT, "language":"portuguese", "duration":0.256,
            "segments":[{"start":0,"end":0.256,"text":TRANSCRIPT}]
        }));
        speech.before = Duration::from_secs(2);
        let mut replies = vec![speech.clone(), speech.clone(), speech];
        if mode == "speech" {
            replies[0].status = 403;
            replies[0].body = json!({"error":{"message":"fixture denial"}})
                .to_string()
                .into_bytes();
        }
        let speech_server = service_host::Server::new(replies);
        let text_count = if mode == "speech" { 2 } else { 3 };
        let text_server = service_host::Server::new(vec![summary(); text_count]);
        let requests = speech_server.requests.clone();
        let responses = speech_server.responses.clone();
        let overlapping = std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(10);
            while Instant::now() < until {
                if requests.lock().unwrap().len() == 3 {
                    return *responses.lock().unwrap() == 0;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            false
        });
        assert_eq!(
            execute(
                &source,
                native_mode,
                &json!({
                    "recordings":true, "root":data, "speech_port":speech_server.port, "port":text_server.port
                }),
                &root,
                &binary
            ),
            "true\n"
        );
        assert!(
            overlapping.join().unwrap(),
            "recording requests did not overlap"
        );
        assert_eq!(speech_server.count(), 3);
        assert_eq!(text_server.count(), text_count);
        assert_eq!(fs::read(data.join("input.wav")).unwrap(), audio);
        let mut saved = 0;
        for name in ["first.txt", "second.txt", "third.txt"] {
            let path = data.join(name);
            if mode == "collision" && name == "second.txt" {
                assert_eq!(fs::read(path).unwrap(), b"KEEP ORIGINAL");
            } else if path.exists() {
                assert_eq!(fs::read(path).unwrap(), SUMMARY.as_bytes());
                saved += 1;
            } else {
                assert_eq!(mode, "speech");
            }
        }
        assert_eq!(saved, if mode == "none" { 3 } else { 2 });
        let observed = fs::read_dir(&data).unwrap().count();
        assert_eq!(observed, if mode == "speech" { 3 } else { 4 });
    }
}

#[test]
fn concurrent_recordings_preserve_order_and_durable_reports() {
    recording_batch("none");
}

#[test]
fn concurrent_recordings_keep_useful_results_on_one_save_failure() {
    recording_batch("collision");
}

#[test]
fn concurrent_recordings_collect_a_transcription_failure() {
    recording_batch("speech");
}
