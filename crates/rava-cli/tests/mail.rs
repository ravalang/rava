#[path = "../../rava-host/tests/support/mail_host.rs"]
mod mail_host;
#[path = "../../rava-host/tests/support/mail_http.rs"]
mod mail_http;
#[path = "../../rava-host/tests/support/smtp_fixture.rs"]
mod smtp_fixture;
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-mail-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn checked(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
fn program(text: &str) -> rava_core::VerifiedProgram {
    let source = rava_source::SourceStore::default()
        .add("mail.rava", text.as_bytes(), Default::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap_or_else(|e| panic!("{text}\n{e:?}"))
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
    let support =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../rava-host/tests/support/mail_host.rs");
    let pure = program.functions()[program.entry().unwrap().0]
        .parameters
        .is_empty();
    let wrapper = format!(
        r#"#[path={support:?}] mod mail_host;
#[unsafe(no_mangle)]pub extern "C" fn fixture_install(){{
  let args=std::env::args().collect::<Vec<_>>();
  let (host,grants)=if {pure}{{(rava_host::Host::memory(),vec![])}}else{{
    let setup=if args[1]=="resend"{{mail_host::Setup::resend(args[2].parse().unwrap())}}else{{mail_host::Setup::smtp(args[2].parse().unwrap(),&args[3],&args[4])}};
    let (host,grant,_)=setup.host();(host,vec![grant])
  }};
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
            "rava-cli-{test_id}/test-integration-test-mail.json"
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
const SEND: &str = r#"def main(using grant of ProviderGrant) ret Outcome of DeliveryReport because MailIssue requires [Network] =
  let provider be when call configure mail(using: grant)
    is perfect with value then
      yield value
    is imperfect with issue then
      return imperfect with MailIssue.Denied
  let first be call recipient(from: "a@example.test")?
  let second be call recipient(from: "b@example.test")?
  let attached be call mail attachment(name: "notes.txt", content: call encode utf8(from: "original bytes 🦉"), type: "text/plain")?
  let document be call make email(subject: "Report 🦉", body: text"Ready for review.", html: present with html"""<p>Ready for review.</p>""", attachments: [attached])?
  return call send message(to: [first, second], content: document, using: provider)
"#;
fn execute_native(binary: &std::path::Path, setup: &mail_host::Setup) -> String {
    checked(
        Command::new(binary)
            .args([
                if setup.adapter == "resend-mail" {
                    "resend".into()
                } else {
                    "smtp".into()
                },
                setup.port.to_string(),
                setup.security.clone(),
                setup.auth.clone(),
            ])
            .current_dir(binary.parent().unwrap())
            .env("PATH", "/usr/bin:/bin")
            .env_remove("RAVA_SYNTHETIC_MAIL")
            .output()
            .unwrap(),
    )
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
fn both(
    p: &rava_core::VerifiedProgram,
    binary: &std::path::Path,
    setup: &mail_host::Setup,
) -> String {
    let (h, g, _) = setup.host();
    let reference = rava_reference::execute_with_host(p, Default::default(), h, vec![g])
        .unwrap()
        .output;
    let actual = execute_native(binary, setup);
    assert_eq!(
        normalized_message_ids(reference),
        normalized_message_ids(actual.clone())
    );
    actual
}
#[test]
fn smtp_native_and_reference_cover_secure_authentication_and_recipients() {
    let f = Fixture::new();
    let p = program(SEND);
    let binary = native(&f, &p);
    for starttls in [false, true] {
        for auth in ["plain", "login", "xoauth2", "oauthbearer", "none"] {
            let server = smtp_fixture::Server::new(smtp_fixture::Scenario {
                starttls,
                ..Default::default()
            });
            let result = both(
                &p,
                &binary,
                &mail_host::Setup::smtp(
                    server.port,
                    if starttls { "starttls" } else { "tls" },
                    auth,
                ),
            );
            assert!(result.starts_with("perfect("));
            assert!(result.contains("Acknowledged"));
            assert_eq!(server.count(), 2);
            for observation in server.observed.lock().unwrap().iter() {
                assert!(observation.tls && !observation.clear_auth);
                assert!(auth == "none" || observation.auth_valid);
                assert!(observation.final_written);
                assert!(
                    String::from_utf8_lossy(&observation.data).contains("multipart/alternative")
                );
            }
        }
    }
    for scenario in [
        smtp_fixture::Scenario {
            rcpt: vec![250, 550],
            ..Default::default()
        },
        smtp_fixture::Scenario {
            rcpt: vec![550, 450],
            ..Default::default()
        },
        smtp_fixture::Scenario {
            disconnect: "final",
            ..Default::default()
        },
        smtp_fixture::Scenario {
            disconnect: "quit",
            ..Default::default()
        },
    ] {
        let server = smtp_fixture::Server::new(scenario.clone());
        let out = both(
            &p,
            &binary,
            &mail_host::Setup::smtp(server.port, "tls", "plain"),
        );
        assert!(out.contains(if scenario.disconnect == "quit" {
            "perfect("
        } else {
            "Incomplete"
        }));
        if scenario.disconnect == "final" {
            assert!(out.contains("Unknown"));
        }
        assert_eq!(server.count(), 2);
    }
}
#[test]
fn resend_native_reference_and_typed_failure_results() {
    let f = Fixture::new();
    let p = program(SEND);
    let binary = native(&f, &p);
    for status in [200, 400, 401, 403, 409, 429, 500] {
        let reply = mail_http::Reply::json(
            status,
            if status == 409 {
                json!({"name":"invalid_idempotent_request"})
            } else {
                json!({"id":"message-1"})
            },
        );
        let server = mail_http::Server::scripted(vec![reply.clone(), reply]);
        let output = both(&p, &binary, &mail_host::Setup::resend(server.port));
        let expected = match status {
            200 => "perfect(",
            400 => "InvalidDocument",
            401 => "InvalidCredential",
            403 => "Denied",
            409 => "IdempotencyConflict",
            429 => "RateLimited",
            _ => "Incomplete",
        };
        assert!(output.contains(expected), "{output}");
        assert_eq!(server.count(), 2);
        for req in server.requests.lock().unwrap().iter() {
            assert_eq!(req.route, "POST /emails HTTP/1.1");
            assert!(req.authorized);
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["subject"], "Report 🦉");
            assert_eq!(
                body["attachments"][0]["content"],
                "b3JpZ2luYWwgYnl0ZXMg8J+m iQ==".replace(' ', "")
            );
        }
    }
    for body in [json!({"id":"message-1"}), json!({"invalid":true})] {
        let mut reply = mail_http::Reply::json(200, body.clone());
        reply.extra_length = 7;
        let server = mail_http::Server::scripted(vec![reply.clone(), reply]);
        let output = both(&p, &binary, &mail_host::Setup::resend(server.port));
        assert!(output.contains("Incomplete"));
        assert!(output.contains(if body.get("id").is_some() {
            "Acknowledged"
        } else {
            "Unknown"
        }));
    }
}
#[test]
fn keyed_submission_is_explicit_and_smtp_does_not_connect() {
    let text=SEND.replace("  return call send message(to: [first, second], content: document, using: provider)","  let key be call delivery key(from: \"stable-delivery\")?\n  return call send keyed message(to: [first, second], content: document, key: key, using: provider)");
    let f = Fixture::new();
    let p = program(&text);
    let binary = native(&f, &p);
    let server = mail_http::Server::ledger();
    let output = both(&p, &binary, &mail_host::Setup::resend(server.port));
    assert!(output.starts_with("perfect("));
    assert_eq!(server.count(), 2);
    for req in server.requests.lock().unwrap().iter() {
        assert_eq!(req.key.as_deref(), Some("stable-delivery"));
    }
    let smtp = smtp_fixture::Server::new(Default::default());
    let output = both(
        &p,
        &binary,
        &mail_host::Setup::smtp(smtp.port, "tls", "plain"),
    );
    assert!(output.contains("UnsupportedFeature"));
    assert_eq!(smtp.count(), 0);
}
#[test]
fn failed_delivery_retains_the_prepared_email() {
    let text=SEND.replace("ret Outcome of DeliveryReport because MailIssue","ret Outcome of String because MailIssue").replace("  return call send message(to: [first, second], content: document, using: provider)","  return when call send message(to: [first, second], content: document, using: provider)\n    is perfect with report then\n      yield perfect with \"submitted\"\n    is imperfect with issue then\n      yield perfect with call plain text(from: call email text(from: document))");
    let f = Fixture::new();
    let p = program(&text);
    let binary = native(&f, &p);
    let reply = mail_http::Reply::json(503, json!({"error":"unavailable"}));
    let server = mail_http::Server::scripted(vec![reply.clone(), reply]);
    let output = both(&p, &binary, &mail_host::Setup::resend(server.port));
    assert_eq!(output, "perfect(\"Ready for review.\")\n");
}
#[test]
fn pure_email_program_runs_after_relocation_without_authority() {
    let source = r#"def main() ret Outcome of String because MailIssue =
  let a be call mail attachment(name: "kept.txt", content: call encode utf8(from: "kept"), type: "text/plain")?
  let document be call make email(subject: "subject", body: text"kept text", html: absent, attachments: [a])?
  return perfect with call plain text(from: call email text(from: document))
"#;
    let f = Fixture::new();
    let p = program(source);
    let binary = native(&f, &p);
    let reference = rava_reference::execute(&p, Default::default())
        .unwrap()
        .output;
    assert_eq!(
        execute_native(&binary, &mail_host::Setup::resend(1)),
        reference
    );
    assert_eq!(reference, "perfect(\"kept text\")\n");
}
#[test]
fn repeated_email_delivery_keeps_managed_storage_bounded() {
    let source=SEND.replace("ret Outcome of DeliveryReport because MailIssue","ret Outcome of Int because MailIssue").replace("  return call send message(to: [first, second], content: document, using: provider)","  let count be repeat with i be 0\n    when i == 24\n      is true then\n        finish with i\n      is false then\n        let report be call send message(to: [first, second], content: document, using: provider)?\n        next with i + 1\n  return perfect with count");
    let f = Fixture::new();
    let p = program(&source);
    let binary = native(&f, &p);
    let server = mail_http::Server::ledger();
    let setup = mail_host::Setup::resend(server.port);
    let (h, g, _) = setup.host();
    let result = rava_reference::execute_with_host(
        &p,
        rava_reference::Config {
            heap_bytes: 512 * 1024,
            ..Default::default()
        },
        h,
        vec![g],
    )
    .unwrap();
    assert_eq!(result.output, "perfect(24)\n");
    assert!(result.statistics.maximum_heap_bytes < 512 * 1024);
    assert_eq!(result.output, execute_native(&binary, &setup));
    assert_eq!(server.count(), 48);
}

#[test]
fn documented_mail_packages_check_offline_and_execute_with_synthetic_authority() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/mail");
    for name in [
        "smtp-tls",
        "smtp-starttls",
        "smtp-oauth2",
        "smtp-relay",
        "resend",
    ] {
        let manifest = root.join(format!("{name}.toml"));
        let original = fs::read(&manifest).unwrap();
        let out = checked(
            Command::new(env!("CARGO_BIN_EXE_rava"))
                .args(["check", "--manifest"])
                .arg(&manifest)
                .arg("--json")
                .env_remove("RAVA_SMTP_SECRET")
                .env_remove("RAVA_RESEND_KEY")
                .env_remove("RAVA_UNUSED_MAIL_CREDENTIAL")
                .output()
                .unwrap(),
        );
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap()["success"],
            true
        );
        assert_eq!(fs::read(&manifest).unwrap(), original);
    }
    let p = program(&fs::read_to_string(root.join("report.rava")).unwrap());
    let f = Fixture::new();
    let binary = native(&f, &p);
    for (status, expected) in [(200, "perfect("), (503, "NotSent")] {
        let reply = mail_http::Reply::json(status, json!({"id":"documented-report"}));
        let server = mail_http::Server::scripted(vec![reply.clone(), reply]);
        let result = both(&p, &binary, &mail_host::Setup::resend(server.port));
        assert!(result.contains(expected), "{result}");
        assert_eq!(server.count(), 2);
    }
    let smtp = smtp_fixture::Server::new(smtp_fixture::Scenario {
        starttls: true,
        ..Default::default()
    });
    let result = both(
        &p,
        &binary,
        &mail_host::Setup::smtp(smtp.port, "starttls", "xoauth2"),
    );
    assert!(result.starts_with("perfect("));
    assert_eq!(smtp.count(), 2);
    let source = fs::read_to_string(root.join("inspect.rava")).unwrap();
    let p = program(&source);
    let f = Fixture::new();
    let binary = native(&f, &p);
    assert_eq!(
        rava_reference::execute(&p, Default::default())
            .unwrap()
            .output,
        execute_native(&binary, &mail_host::Setup::resend(1))
    );
}

#[test]
fn mail_package_lock_detects_sender_and_recipient_policy_changes() {
    let f = Fixture::new();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/mail");
    fs::copy(fixture.join("report.rava"), f.0.join("report.rava")).unwrap();
    let original = fs::read_to_string(fixture.join("smtp-starttls.toml")).unwrap();
    let manifest = f.0.join("rava.toml");
    fs::write(&manifest, &original).unwrap();
    let binary = env!("CARGO_BIN_EXE_rava");
    checked(
        Command::new(binary)
            .args(["lock", "--manifest"])
            .arg(&manifest)
            .env_remove("RAVA_SMTP_SECRET")
            .output()
            .unwrap(),
    );
    checked(
        Command::new(binary)
            .args(["check", "--manifest"])
            .arg(&manifest)
            .arg("--locked")
            .output()
            .unwrap(),
    );
    let lock = fs::read(f.0.join("rava.lock")).unwrap();
    for changed in [
        original.replace("sender@example.test", "another@example.test"),
        original.replace(
            "allowed_recipients = [\"recipient@example.test\"]",
            "allowed_recipients = []",
        ),
        original.replace("authentication = \"login\"", "authentication = \"plain\""),
    ] {
        fs::write(&manifest, changed).unwrap();
        let output = Command::new(binary)
            .args(["check", "--manifest"])
            .arg(&manifest)
            .arg("--locked")
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(fs::read(f.0.join("rava.lock")).unwrap(), lock);
    }
}

#[test]
fn resend_in_progress_keys_are_temporary_and_keep_the_same_explicit_request() {
    let f = Fixture::new();
    let p = program(SEND);
    let binary = native(&f, &p);
    for name in [
        "concurrent_idempotent_requests",
        "resource_locked",
        "unknown",
    ] {
        let reply = mail_http::Reply::json(409, json!({"name":name}));
        let server = mail_http::Server::scripted(vec![reply.clone(), reply]);
        let output = both(&p, &binary, &mail_host::Setup::resend(server.port));
        assert!(output.contains(if name == "unknown" {
            "Incomplete"
        } else {
            "Unavailable"
        }));
        assert!(!output.contains("IdempotencyConflict"));
        assert_eq!(server.count(), 2);
    }
}
