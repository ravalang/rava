//! Configure all three capabilities through native and reference execution, offline.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static ID: AtomicU64 = AtomicU64::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-provider-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn checked(command: &mut Command) -> Output {
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{:?}\n{}\n{}",
        command,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn write_package(dir: &Path, service: &str, adapter: Option<(&str, &str)>, config: bool) {
    let operation = match service {
        "speech" => "transcribe",
        "text" => "summarize",
        _ => "send",
    };
    let typename = match service {
        "speech" => "SpeechProvider",
        "text" => "TextProvider",
        _ => "MailProvider",
    };
    fs::write(dir.join("main.rava"),format!("domain App\n\ndef main(using authority of ProviderGrant) ret Outcome of {typename} because InitializationIssue =\n  return call configure {service}(using: authority)\n")).unwrap();
    let mut manifest = format!(
        "[project]\nname='provider-test'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[modules]\nApp='main.rava'\n[grants.service]\nkind='provider'\noperations=['{operation}']\nendpoints=['https://example.invalid']\ncredential_env='RAVA_SYNTHETIC_CONFIGURATION'\nmaximum_bytes=1024\ntimeout_nanoseconds=1000000000\n"
    );
    if let Some((implementation, version)) = adapter {
        manifest += &format!(
            "[adapters.local]\nimplementation='{implementation}'\nversion='{version}'\ngrant='service'\n"
        );
        if config {
            manifest += "[adapters.local.config]\n";
            manifest += match service {
                "speech" => {
                    "model='whisper-1'\nlanguage='auto'\ntimestamps=true\ndiarization=false\n"
                }
                "text" => {
                    "model='test-model'\nlanguage='pt'\nmaximum_output_tokens=16\nsummary_policy='complete'\n"
                }
                _ => "sender='fixture@example.test'\n",
            };
        }
    }
    fs::write(dir.join("rava.toml"), manifest).unwrap();
}
#[test]
fn configuration_native_reference_and_relocated_execution() {
    for (service, implementation) in [
        ("speech", "openai-speech"),
        ("text", "openai-text"),
        ("mail", "resend-mail"),
    ] {
        let d = Directory::new();
        write_package(&d.0, service, Some((implementation, "1.0.0")), true);
        let manifest = d.0.join("rava.toml");
        let compiler = env!("CARGO_BIN_EXE_rava");
        checked(
            Command::new(compiler)
                .args(["check", "--manifest"])
                .arg(&manifest)
                .env_remove("RAVA_SYNTHETIC_CONFIGURATION"),
        );
        let executable = d.0.join("app");
        checked(
            Command::new(compiler)
                .args(["build", "--manifest"])
                .arg(&manifest)
                .args(["--entry", "App.main", "-o"])
                .arg(&executable)
                .env_remove("RAVA_SYNTHETIC_CONFIGURATION"),
        );
        fs::create_dir(d.0.join("relocated")).unwrap();
        let moved = d.0.join("relocated/app");
        fs::rename(&executable, &moved).unwrap();
        for (secret, expected) in [
            (None, "imperfect(InitializationIssue.MissingCredential)"),
            (
                Some("synthetic-local-token"),
                match service {
                    "speech" => "perfect(SpeechProvider)",
                    "text" => "perfect(TextProvider)",
                    _ => "perfect(MailProvider)",
                },
            ),
            (
                Some("invalid\ncredential"),
                "imperfect(InitializationIssue.InvalidConfiguration)",
            ),
        ] {
            let mut reference = Command::new(compiler);
            reference
                .args(["reference", "--manifest"])
                .arg(&manifest)
                .args(["--entry", "App.main", "--grant", "using=service"]);
            let mut native = Command::new(&moved);
            native
                .current_dir(moved.parent().unwrap())
                .args(["--manifest"])
                .arg(&manifest)
                .args(["--grant", "using=service"]);
            for cmd in [&mut reference, &mut native] {
                cmd.env_remove("RAVA_SYNTHETIC_CONFIGURATION");
                if let Some(secret) = secret {
                    cmd.env("RAVA_SYNTHETIC_CONFIGURATION", secret);
                }
                let out = checked(cmd);
                assert_eq!(
                    String::from_utf8(out.stdout).unwrap(),
                    format!("{expected}\n")
                );
                assert!(out.stderr.is_empty());
            }
        }
    }
}
#[test]
fn absent_adapter_and_exact_version_initialize_as_outcomes() {
    for (adapter, expected) in [
        (None, "AdapterUnavailable"),
        (Some(("uninstalled", "1.0.0")), "AdapterUnavailable"),
        (Some(("openai-text", "99.0.0")), "IncompatibleVersion"),
    ] {
        let d = Directory::new();
        write_package(&d.0, "text", adapter, false);
        let out = checked(
            Command::new(env!("CARGO_BIN_EXE_rava"))
                .args(["reference", "--manifest"])
                .arg(d.0.join("rava.toml"))
                .args(["--entry", "App.main", "--grant", "using=service"])
                .env_remove("RAVA_SYNTHETIC_CONFIGURATION"),
        );
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("imperfect(InitializationIssue.{expected})\n")
        );
    }
}
#[test]
fn source_rejects_provider_storage_construction_projection_and_comparison() {
    let d = Directory::new();
    for ty in [
        "ProviderGrant",
        "SpeechProvider",
        "TextProvider",
        "MailProvider",
    ] {
        let (field, input) = if ty == "ProviderGrant" {
            ("_storage", "Int")
        } else {
            ("_grant", "ProviderGrant")
        };
        let cases = [
            format!("def main(value of {input}) ret {ty} =\n  return {ty} {{{field}: value}}\n"),
            format!("def main(value of {ty}) ret {input} =\n  return value.{field}\n"),
            format!("def main(value of {ty}) ret Bool =\n  return value is value\n"),
        ];
        for source in cases {
            fs::write(d.0.join("bad.rava"), &source).unwrap();
            let out = Command::new(env!("CARGO_BIN_EXE_rava"))
                .arg("check")
                .arg(d.0.join("bad.rava"))
                .arg("--json")
                .output()
                .unwrap();
            assert!(!out.status.success(), "{source}");
            let report: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
            assert_eq!(report["diagnostics"][0]["code"], "E_TYPE");
        }
    }
}
#[test]
fn typed_providers_are_configured_from_grants_instead_of_launched_directly() {
    let d = Directory::new();
    for ty in ["SpeechProvider", "TextProvider", "MailProvider"] {
        fs::write(
            d.0.join("entry.rava"),
            format!("def main(using provider of {ty}) ret Bool =\n  return true\n"),
        )
        .unwrap();
        for action in ["build", "reference"] {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_rava"));
            cmd.arg(action).arg(d.0.join("entry.rava")).arg("--json");
            if action == "build" {
                cmd.arg("-o").arg(d.0.join("unlaunched"));
            }
            let out = cmd.output().unwrap();
            assert!(!out.status.success());
            let report: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
            let diagnostic = &report["diagnostics"][0];
            assert_eq!(diagnostic["code"], "E_ENTRY");
            assert_eq!(
                diagnostic["explanation"]["reason"],
                "backend.entry_requirement"
            );
            let facts = diagnostic["explanation"]["facts"].as_array().unwrap();
            assert!(facts.iter().any(|f| f["value"]["kind"] == "binding"
                && f["value"]["type"] == ty
                && f["value"]["label"] == "using"));
            assert!(facts.iter().any(|f| {
                f["value"]["kind"] == "alternatives"
                    && f["value"]["namespace"] == "entry capability"
                    && f["value"]["names"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|n| n == "ProviderGrant")
            }));
        }
    }
}
#[test]
fn repeated_captured_configuration_uses_bounded_native_and_reference_storage() {
    let d = Directory::new();
    write_package(&d.0, "text", Some(("openai-text", "1.0.0")), true);
    let program = r#"domain App

def main(using grant of ProviderGrant) ret Bool =
  let configure be function() ret Outcome of TextProvider because InitializationIssue =
    return call configure text(using: grant)
  return repeat with state be 0
    when state
      is 1000 then
        finish with true
      otherwise
        when call configure()
          is perfect with provider then
            next with state + 1
          is imperfect with issue then
            finish with false
"#;
    fs::write(d.0.join("main.rava"), program).unwrap();
    for action in ["reference", "run"] {
        let out = checked(
            Command::new(env!("CARGO_BIN_EXE_rava"))
                .args([action, "--manifest"])
                .arg(d.0.join("rava.toml"))
                .args(["--entry", "App.main", "--grant", "using=service"])
                .env("RAVA_SYNTHETIC_CONFIGURATION", "fixture-token")
                .env("RAVA_MAX_HEAP_BYTES", "32768")
                .env("RAVA_MAX_VALUES", "128"),
        );
        assert_eq!(out.stdout, b"true\n");
    }
}

#[test]
fn all_added_provider_examples_check_without_credentials() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/services");
    for name in [
        "xai",
        "anthropic",
        "gemini",
        "groq",
        "deepseek",
        "deepgram",
        "assemblyai",
    ] {
        let manifest = root.join(format!("{name}.toml"));
        let before = fs::read(&manifest).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        command
            .args(["check", "--manifest"])
            .arg(&manifest)
            .arg("--json");
        for key in [
            "RAVA_OPENAI_KEY",
            "RAVA_XAI_KEY",
            "RAVA_ANTHROPIC_KEY",
            "RAVA_GEMINI_KEY",
            "RAVA_GROQ_KEY",
            "RAVA_DEEPSEEK_KEY",
            "RAVA_DEEPGRAM_KEY",
            "RAVA_ASSEMBLYAI_KEY",
        ] {
            command.env_remove(key);
        }
        let output = checked(&mut command);
        assert!(output.stderr.is_empty());
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["success"], true, "{name}");
        assert_eq!(fs::read(&manifest).unwrap(), before);
    }
}
