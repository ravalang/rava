#[allow(dead_code)]
#[path = "../../rava-host/tests/support/mail_http.rs"]
mod mail_http;
#[allow(dead_code)]
#[path = "support/service_host.rs"]
mod service_host;
#[path = "../../rava-host/tests/support/smtp_fixture.rs"]
mod smtp_fixture;
#[path = "support/workflow_host.rs"]
mod workflow_host;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-workflow-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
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
fn program(text: &str) -> rava_core::VerifiedProgram {
    let s = rava_source::SourceStore::default()
        .add("meeting-delivery.rava", text.as_bytes(), Default::default())
        .unwrap();
    rava_compiler::compile(&s).unwrap_or_else(|e| panic!("{e:?}"))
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
    let support = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/support/workflow_host.rs");
    let wrapper = format!(
        r#"#[path={support:?}] mod workflow_host;
#[unsafe(no_mangle)]pub extern "C" fn fixture_install(){{
 let path=std::env::args().nth(1).unwrap();
 let config:serde_json::Value=serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
 let (host,grants)=workflow_host::configured(&config);
 rava_runtime::install_native_host(host,grants).unwrap();
}}
unsafe extern "C"{{fn rava_program_main()->i32;}}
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
            "rava-cli-{test_id}/test-integration-test-service_workflows.json"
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
fn normalized_message_ids(mut text: String) -> String {
    let mut offset = 0;
    while let Some(at) = text[offset..].find("@rava.invalid").map(|n| n + offset) {
        let mut start = at;
        while start > 0
            && (text.as_bytes()[start - 1].is_ascii_hexdigit()
                || text.as_bytes()[start - 1] == b'.')
        {
            start -= 1;
        }
        let id = &text[start..at];
        assert_eq!(id.split('.').count(), 3, "{id}");
        assert!(
            id.split('.')
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_hexdigit()))
        );
        let end = at + "@rava.invalid".len();
        text.replace_range(start..end, "generated-smtp-message");
        offset = start + "generated-smtp-message".len();
    }
    text
}
const TRANSCRIPT: &str = "A equipa reviu os testes.";
const SUMMARY: &str = "Os testes passaram & o relatório está pronto.";
const RENDERED: &str = "<article><h1>Meeting report</h1><p>Os testes passaram &amp; o relatório está pronto.</p></article>";
const SOURCE: &str = include_str!("../../../examples/workflows/meeting-delivery.rava");
const AUDIO: &[u8] = include_bytes!("../../../examples/workflows/input/input.wav");
fn speech() -> service_host::Reply {
    service_host::Reply::json(
        json!({"task":"transcribe","text":TRANSCRIPT,"language":"portuguese","duration":0.256,"segments":[{"start":0,"end":0.256,"text":TRANSCRIPT}]}),
    )
}
fn summary() -> service_host::Reply {
    let content =
        json!({"language":"pt","paragraphs":[SUMMARY],"references":["unit:0"],"complete":true});
    service_host::Reply::json(
        json!({"object":"response","id":"summary-1","model":"fixture-model","status":"completed","error":null,"incomplete_details":null,"output":[{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":content.to_string()}]}]}),
    )
}
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    expected: &'static str,
    counts: [usize; 3],
    file: &'static str,
    retained: u8,
}
const CASES: &[Case] = &[
    Case {
        name: "speech-partial-revocation",
        expected: "Incomplete",
        counts: [1, 0, 0],
        file: "none",
        retained: 1,
    },
    Case {
        name: "text-partial-revocation",
        expected: "Incomplete",
        counts: [1, 1, 0],
        file: "none",
        retained: 2,
    },
    Case {
        name: "success-api",
        expected: "perfect(",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "success-tls",
        expected: "perfect(",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "success-starttls",
        expected: "perfect(",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "missing-input",
        expected: "Input",
        counts: [0, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "malformed-input",
        expected: "MalformedMedia",
        counts: [0, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "missing-speech",
        expected: "MissingCredential",
        counts: [0, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "missing-text",
        expected: "MissingCredential",
        counts: [0, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "missing-mail",
        expected: "MissingCredential",
        counts: [0, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "initial-revocation",
        expected: "launch rejected: revoked",
        counts: [0, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "speech-rate",
        expected: "RateLimited",
        counts: [1, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "speech-invalid",
        expected: "InvalidResponse",
        counts: [1, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "speech-partial",
        expected: "Incomplete",
        counts: [1, 0, 0],
        file: "none",
        retained: 1,
    },
    Case {
        name: "speech-deadline",
        expected: "SpeechIssue.DeadlineExceeded(CommitState.NotSubmitted)",
        counts: [0, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "speech-revocation",
        expected: "Cancelled",
        counts: [1, 0, 0],
        file: "none",
        retained: 0,
    },
    Case {
        name: "text-rate",
        expected: "RateLimited",
        counts: [1, 1, 0],
        file: "none",
        retained: 1,
    },
    Case {
        name: "text-invalid",
        expected: "InvalidResponse",
        counts: [1, 1, 0],
        file: "none",
        retained: 1,
    },
    Case {
        name: "text-partial",
        expected: "Incomplete",
        counts: [1, 1, 0],
        file: "none",
        retained: 2,
    },
    Case {
        name: "text-refused",
        expected: "Refused",
        counts: [1, 1, 0],
        file: "none",
        retained: 1,
    },
    Case {
        name: "text-deadline",
        expected: "TextServiceIssue.DeadlineExceeded(CommitState.NotSubmitted)",
        counts: [1, 0, 0],
        file: "none",
        retained: 1,
    },
    Case {
        name: "text-revocation",
        expected: "Cancelled",
        counts: [1, 1, 0],
        file: "none",
        retained: 1,
    },
    Case {
        name: "invalid-document",
        expected: "InvalidDocument",
        counts: [1, 1, 0],
        file: "none",
        retained: 2,
    },
    Case {
        name: "save-exists",
        expected: "AlreadyExists",
        counts: [1, 1, 0],
        file: "sentinel",
        retained: 2,
    },
    Case {
        name: "save-limit",
        expected: "Persistence",
        counts: [1, 1, 0],
        file: "none",
        retained: 2,
    },
    Case {
        name: "mail-denied",
        expected: "Denied",
        counts: [1, 1, 0],
        file: "report",
        retained: 2,
    },
    Case {
        name: "mail-rate",
        expected: "RateLimited",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "mail-credential",
        expected: "InvalidCredential",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "mail-interrupted",
        expected: "Incomplete",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "mail-unknown",
        expected: "Unknown",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "mail-revocation",
        expected: "Cancelled",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "smtp-partial",
        expected: "Incomplete",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
    Case {
        name: "smtp-disconnected",
        expected: "Unknown",
        counts: [1, 1, 1],
        file: "report",
        retained: 2,
    },
];
fn one(
    case: Case,
    p: &rava_core::VerifiedProgram,
    executable: &std::path::Path,
    native: bool,
    evidence_variable: &str,
    source: &str,
) -> String {
    let root = Fixture::new();
    let input = root.0.join("input.wav");
    if case.name != "missing-input" {
        fs::write(
            &input,
            if case.name == "malformed-input" {
                &AUDIO[..AUDIO.len() - 1]
            } else {
                AUDIO
            },
        )
        .unwrap();
    }
    if case.file == "sentinel" {
        fs::write(root.0.join("report.html"), "existing report").unwrap();
    }
    let mut sp = speech();
    let mut tx = summary();
    let mut mr = mail_http::Reply::json(200, json!({"id":"delivery-1"}));
    let mut settings = json!({"root":root.0,"missing":"","small_output":case.name=="save-limit","deny_mail":case.name=="mail-denied","initial_revocation":case.name=="initial-revocation"});
    if let Some(stage) = case
        .name
        .strip_prefix("missing-")
        .filter(|s| ["speech", "text", "mail"].contains(s))
    {
        settings["missing"] = json!(stage);
    }
    match case.name {
        "speech-partial-revocation" => {
            sp.extra_length = 9;
            sp.after = Duration::from_secs(1);
        }
        "text-partial-revocation" => {
            tx.extra_length = 9;
            tx.after = Duration::from_secs(1);
        }

        "speech-rate" => sp.status = 429,
        "speech-invalid" => sp.body = b"{".to_vec(),
        "speech-partial" => sp.extra_length = 9,
        "text-rate" => tx.status = 429,
        "text-invalid" => tx.body = b"{".to_vec(),
        "text-partial" => tx.extra_length = 9,
        "text-refused" => {
            let mut value: Value = serde_json::from_slice(&tx.body).unwrap();
            value["output"][0]["content"] =
                json!([{"type":"refusal","refusal":"synthetic refusal"}]);
            tx.body = value.to_string().into_bytes();
        }
        "speech-revocation" => sp.before = Duration::from_secs(1),
        "text-revocation" => tx.before = Duration::from_secs(1),
        "mail-rate" => mr.status = 429,
        "mail-credential" => mr.status = 401,
        "mail-interrupted" => mr.extra_length = 9,
        "mail-unknown" => {
            mr.extra_length = 9;
            mr.body = b"{".to_vec();
        }
        "mail-revocation" => mr.before = Duration::from_secs(1),
        _ => {}
    }
    // Composition deadlines stop the selected operation during DNS, preserving
    // exact submission/retention assertions in both engines. Real HTTPS header
    // and body deadlines remain covered by rava-host's provider_transport tests.
    if let Some(stage) = case.name.strip_suffix("-deadline") {
        settings["deadline"] = json!(stage);
    }
    if let Some(stage) = case
        .name
        .strip_suffix("-revocation")
        .filter(|s| *s != "initial")
    {
        settings["revoke"] = json!(stage.strip_suffix("-partial").unwrap_or(stage));
    }
    let speech = service_host::Server::new(vec![sp]);
    let text = service_host::Server::new(vec![tx]);
    let smtp = match case.name {
        "success-tls" | "success-starttls" | "smtp-partial" | "smtp-disconnected" => {
            Some(smtp_fixture::Server::new(smtp_fixture::Scenario {
                starttls: case.name == "success-starttls",
                rcpt: if case.name == "smtp-partial" {
                    vec![250, 550]
                } else {
                    vec![]
                },
                disconnect: if case.name == "smtp-disconnected" {
                    "final"
                } else {
                    ""
                },
                ..Default::default()
            }))
        }
        _ => None,
    };
    let mail = mail_http::Server::scripted(vec![mr]);
    settings["speech_port"] = json!(speech.port);
    settings["text_port"] = json!(text.port);
    settings["mail_port"] = json!(smtp.as_ref().map_or(mail.port, |s| s.port));
    if smtp.is_some() {
        settings["smtp"] = json!(if case.name == "success-starttls" {
            "starttls"
        } else {
            "tls"
        });
    }
    let trigger = if let Some(stage) = settings["revoke"].as_str() {
        let sp = speech.requests.clone();
        let sp_received = speech.responses.clone();
        let tx_received = text.responses.clone();
        let partial = case.name.contains("partial-revocation");
        let tx = text.requests.clone();
        let ml = mail.requests.clone();
        let marker = root.0.join("revoke-now");
        let stage = stage.to_owned();
        Some(std::thread::spawn(move || {
            // The wait ends as soon as the stage is reached; the bound only stops a run that never
            // reaches it, and it includes the program's start on a loaded machine.
            let end = Instant::now() + Duration::from_secs(60);
            loop {
                let ready = match stage.as_str() {
                    "speech" => {
                        if partial {
                            *sp_received.lock().unwrap() > 0
                        } else {
                            !sp.lock().unwrap().is_empty()
                        }
                    }
                    "text" => {
                        if partial {
                            *tx_received.lock().unwrap() > 0
                        } else {
                            !tx.lock().unwrap().is_empty()
                        }
                    }
                    "mail" => !ml.lock().unwrap().is_empty(),
                    _ => false,
                };
                if ready {
                    if partial {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    fs::write(&marker, b"revoke").unwrap();
                    return;
                }
                assert!(
                    Instant::now() < end,
                    "operation never reached revocation point"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }))
    } else {
        None
    };
    let output = if native {
        let config = root.0.join("host.json");
        fs::write(&config, settings.to_string()).unwrap();
        {
            let response = Command::new(executable)
                .arg(&config)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .current_dir(executable.parent().unwrap())
                .output()
                .unwrap();
            if case.name == "initial-revocation" {
                assert!(!response.status.success());
                assert!(String::from_utf8_lossy(&response.stderr).contains("revoked"));
                "launch rejected: revoked".into()
            } else {
                checked(response)
            }
        }
    } else {
        let (host, grants) = workflow_host::configured(&settings);
        let result = rava_reference::execute_with_host(
            p,
            rava_reference::Config {
                heap_bytes: 2 * 1024 * 1024,
                ..Default::default()
            },
            host,
            grants,
        );
        if case.name == "initial-revocation" {
            let error = result.unwrap_err();
            assert!(error.to_string().contains("revoked"));
            "launch rejected: revoked".into()
        } else {
            let result = result.unwrap();
            assert!(result.statistics.maximum_heap_bytes < 2 * 1024 * 1024);
            result.output
        }
    };
    if let Some(t) = trigger {
        t.join().unwrap();
    }
    assert!(
        output.contains(case.expected),
        "{} {}: {output}",
        case.name,
        if native { "native" } else { "reference" }
    );
    if case.name.starts_with("success-") {
        assert!(output.starts_with("perfect("));
    } else if case.name != "initial-revocation" {
        assert!(output.starts_with("imperfect("), "{output}");
    }
    if case.name.contains("partial-revocation") {
        assert!(output.contains("Cancelled"), "{output}");
        assert!(
            output.contains("Acknowledged"),
            "partial receipt lost: {output}"
        );
    }
    let counts = [
        speech.count(),
        text.count(),
        smtp.as_ref().map_or_else(|| mail.count(), |s| s.count()),
    ];
    assert_eq!(counts, case.counts, "{}", case.name);
    if case.retained > 0 {
        assert!(
            output.contains(TRANSCRIPT),
            "{} lost transcript: {output}",
            case.name
        );
    }
    if case.retained > 1 {
        assert!(
            output.contains(SUMMARY),
            "{} lost summary: {output}",
            case.name
        );
    }
    if case.name.ends_with("-deadline") {
        assert_eq!(output.contains(TRANSCRIPT), case.retained > 0, "{output}");
        assert!(!output.contains(SUMMARY), "{output}");
    }
    let saved = fs::read(root.0.join("report.html")).ok();
    match case.file {
        "report" => assert_eq!(saved.as_deref(), Some(RENDERED.as_bytes())),
        "sentinel" => assert_eq!(saved.as_deref(), Some(b"existing report".as_slice())),
        _ => assert!(saved.is_none()),
    };
    if case.file == "report" {
        assert!(output.contains("Durable"), "missing receipt: {output}");
    }
    for request in speech.requests.lock().unwrap().iter() {
        assert!(request.starts_with(b"POST /v1/audio/transcriptions HTTP/1.1"));
        assert!(request.windows(AUDIO.len()).any(|s| s == AUDIO));
    }
    for request in text.requests.lock().unwrap().iter() {
        assert!(request.starts_with(b"POST /v1/responses HTTP/1.1"));
        let raw = String::from_utf8_lossy(request);
        assert!(raw.contains(TRANSCRIPT));
    }
    for request in mail.requests.lock().unwrap().iter() {
        assert!(request.authorized);
        let value: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(value["text"], SUMMARY);
        assert_eq!(value["html"], RENDERED);
        assert_eq!(
            STANDARD
                .decode(value["attachments"][0]["content"].as_str().unwrap())
                .unwrap(),
            SUMMARY.as_bytes()
        );
    }
    if let Some(s) = &smtp {
        for observation in s.observed.lock().unwrap().iter() {
            assert!(observation.tls && observation.auth_valid);
            assert!(!observation.clear_auth);
            assert!(
                String::from_utf8_lossy(&observation.data)
                    .contains(&STANDARD.encode(SUMMARY.as_bytes()))
            );
        }
    }
    if input.exists() {
        assert_eq!(
            fs::read(&input).unwrap(),
            if case.name == "malformed-input" {
                AUDIO[..AUDIO.len() - 1].to_vec()
            } else {
                AUDIO.to_vec()
            }
        );
    }
    let record = json!({"case":case.name,"engine":if native{"native"}else{"reference"},"expected":case.expected,"status":"passed","requests":counts,"saved":case.file,"retained":case.retained,"output":output,
        "source_sha256":[rava_compiler::package::hash(source.as_bytes())],
        "saved_content":saved.as_ref().map(|s|String::from_utf8_lossy(s)),
        "saved_sha256":saved.as_ref().map(|s|rava_compiler::package::hash(s)),
        "relocated_native_sha256":if native { Some(rava_compiler::package::hash(&fs::read(executable).unwrap())) } else { None }});
    if let Some(path) = std::env::var_os(evidence_variable) {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(f, "{record}").unwrap();
    }
    println!(
        "WORKFLOW_PASS {} {}",
        case.name,
        if native { "native" } else { "reference" }
    );
    normalized_message_ids(output)
}
#[test]
fn recording_to_delivery_matrix_retains_results_and_stops_dependent_work() {
    assert_eq!(CASES.len(), 33);
    let base = Fixture::new();
    let p = program(SOURCE);
    let binary = native(&base, &p);
    let invalid = SOURCE.replace(
        "subject: \"Meeting report\"",
        "subject: \"Bad\\r\\nSubject\"",
    );
    let invalid_p = program(&invalid);
    let invalid_dir = Fixture::new();
    let invalid_binary = native(&invalid_dir, &invalid_p);
    for &case in CASES {
        let (p, executable) = if case.name == "invalid-document" {
            (&invalid_p, &invalid_binary)
        } else {
            (&p, &binary)
        };
        let source = if case.name == "invalid-document" {
            &invalid
        } else {
            SOURCE
        };
        let reference = one(case, p, executable, false, "RAVA_WORKFLOW_EVIDENCE", source);
        let native = one(case, p, executable, true, "RAVA_WORKFLOW_EVIDENCE", source);
        assert_eq!(reference, native, "{} native/reference mismatch", case.name);
    }
}
#[test]
fn complete_meeting_delivery_uses_local_peers_and_retains_results() {
    let source = include_str!("../../../examples/complete/meeting-delivery.rava");
    let p = program(source);
    let base = Fixture::new();
    let binary = native(&base, &p);
    for name in ["success-api", "speech-partial", "save-exists", "mail-rate"] {
        let case = *CASES.iter().find(|c| c.name == name).unwrap();
        let reference = one(
            case,
            &p,
            &binary,
            false,
            "RAVA_COMPLETE_MEETING_EVIDENCE",
            source,
        );
        let native = one(
            case,
            &p,
            &binary,
            true,
            "RAVA_COMPLETE_MEETING_EVIDENCE",
            source,
        );
        assert_eq!(reference, native, "{name} native/reference mismatch");
    }
}
#[test]
fn workflow_manifest_checks_without_credentials_and_preserves_source() {
    let manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/workflows/rava.toml");
    let source = fs::read(&manifest).unwrap();
    let output = checked(
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .args(["check", "--manifest"])
            .arg(&manifest)
            .arg("--json")
            .env_remove("RAVA_OPENAI_KEY")
            .env_remove("RAVA_RESEND_KEY")
            .output()
            .unwrap(),
    );
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap()["success"],
        true
    );
    assert_eq!(fs::read(&manifest).unwrap(), source);
}
