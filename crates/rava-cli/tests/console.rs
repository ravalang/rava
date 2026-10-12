//! Console raw streams and explicit process completion through both engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use rava_host::{
    Host, IOWorkPolicy, Kind, Persistence, Request,
    console::{Channel, TerminalInfo},
};
use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};
fn memory() -> (
    Host,
    rava_host::Grant,
    std::sync::Arc<rava_host::console::MemoryConsole>,
) {
    let mut h = Host::memory();
    let fixture = h
        .install_console_memory(vec![0, 255, 65, 10], [TerminalInfo::default(); 3])
        .unwrap();
    h.install_io_work(IOWorkPolicy::release(rava_host::RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    let g = h
        .grant(Request {
            name: "terminal".into(),
            kind: Kind::Console,
            root: None,
            maximum: 64,
            persistence: Persistence::Written,
            provider: None,
            file_policy: None,
        })
        .unwrap();
    (h, g, fixture)
}
fn root() -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let p = std::env::temp_dir().join(format!(
        "rava-console-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&p).unwrap();
    p.canonicalize().unwrap()
}
fn build(p: &rava_core::VerifiedProgram, path: &std::path::Path) {
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    rava_codegen::build(
        p,
        path,
        &rava_codegen::Toolchain {
            clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
            runtime: profile.join("librava_runtime.a"),
        },
    )
    .unwrap();
}
#[test]
fn console_rendering_and_exit_status_agree_between_engines() {
    let f = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-console.json"
    ))
    .unwrap();
    for result in f.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
    let root = root();
    for code in [0, 1, 37, 255] {
        let p=f.program(&format!("import Rava.Console as Terminal\ndef main() ret Terminal.ExitStatus =\n  return when call Terminal.exit status(code: {code})\n    is perfect with status then\n      yield status\n    is anything then\n      yield call Terminal.failure()\n"));
        let r = rava_reference::execute(&p, Default::default()).unwrap();
        assert_eq!((r.exit_status, r.output), (code, String::new()));
        let exe = root.join(format!("exit-{code}"));
        build(&p, &exe);
        let result = Command::new(&exe).output().unwrap();
        assert_eq!(result.status.code(), Some(code as i32));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.is_empty());
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn console_raw_bytes_roundtrip_and_json_refuses_before_execution() {
    let f = strings::Fixture::new();
    let source = include_str!("../../rava-compiler/tests/fixtures/standard-console-host.rava");
    let p = f.program(source);
    let (h, g, fixture) = memory();
    let result = rava_reference::execute_with_host(&p, Default::default(), h, vec![g]).unwrap();
    assert_eq!((result.exit_status, result.output), (0, String::new()));
    for channel in [Channel::Output, Channel::Error] {
        assert_eq!(fixture.output(channel), [0, 255, 65, 10]);
    }
    let root = root();
    let exe = root.join("program");
    build(&p, &exe);
    let manifest = root.join("rava.toml");
    fs::write(
        &manifest,
        "[grants.terminal]\nkind = \"console\"\nmaximum_bytes = 64\n",
    )
    .unwrap();
    let mut child = Command::new(&exe)
        .args(["--manifest"])
        .arg(&manifest)
        .args(["--grant", "using=terminal"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&[0, 255, 65, 10])
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(0), "{:?}", result);
    assert_eq!(result.stdout, [0, 255, 65, 10]);
    assert_eq!(result.stderr, [0, 255, 65, 10]);
    let sourcepath = root.join("main.rava");
    fs::write(&sourcepath, source).unwrap();
    let library = root.join("stdlib");
    rava_stdlib::write_payload(&library).unwrap();
    fs::write(&manifest,"[project]\nname=\"console-check\"\nlanguage=\"0.0.2\"\nunicode=\"16.0.0\"\nmarkdown=\"commonmark-0.31.2-safe\"\n[standard]\nmodules=[\"Rava.Console\",\"Rava.IO\"]\n[modules]\n\"ConsoleHost\"=\"main.rava\"\n[grants.terminal]\nkind=\"console\"\nmaximum_bytes=64\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("reference")
        .args(["--json", "--grant", "using=terminal", "--manifest"])
        .arg(&manifest)
        .env("RAVA_STANDARD_LIBRARY", &library)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1), "{:?}", result);
    let value: serde_json::Value = serde_json::from_slice(&result.stderr).unwrap();
    assert!(value.to_string().contains("E_LAUNCH"), "{value}");
    let mut child = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("reference")
        .args(["--grant", "using=terminal", "--manifest"])
        .arg(&manifest)
        .env("RAVA_STANDARD_LIBRARY", &library)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&[0, 255, 65, 10])
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(0), "{result:?}");
    assert_eq!(result.stdout, [0, 255, 65, 10]);
    assert_eq!(result.stderr, [0, 255, 65, 10]);
    for replacement in [
        "maximum_bytes=0",
        "maximum_bytes=64\nroot=\".\"",
        "maximum_bytes=64\npersistence=\"durable\"",
    ] {
        let original = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, original.replace("maximum_bytes=64", replacement)).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_rava"))
            .args(["check", "--json", "--manifest"])
            .arg(&manifest)
            .env("RAVA_STANDARD_LIBRARY", &library)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("E_MANIFEST"));
        fs::write(&manifest, original).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}
/// Runs `command` with `input` on standard input.
fn feed(mut command: Command, input: &[u8]) -> std::process::Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}
#[test]
fn a_policy_console_grant_reads_only_with_read_and_counts_only_writes() {
    let f = strings::Fixture::new();
    let source = include_str!("../../rava-compiler/tests/fixtures/standard-console-host.rava");
    let root = root();
    let exe = root.join("program");
    build(&f.program(source), &exe);
    fs::write(root.join("main.rava"), source).unwrap();
    let library = root.join("stdlib");
    rava_stdlib::write_payload(&library).unwrap();
    let manifest = root.join("rava.toml");
    fs::write(&manifest, "[project]\nname=\"console-policy\"\nlanguage=\"0.0.2\"\nunicode=\"16.0.0\"\nmarkdown=\"commonmark-0.31.2-safe\"\n[standard]\nmodules=[\"Rava.Console\",\"Rava.IO\"]\n[modules]\n\"ConsoleHost\"=\"main.rava\"\n[grants]\n").unwrap();
    let policy = root.join("policy.toml");
    let input = [0, 255, 65, 10];
    for (actions, succeeds) in [("[\"read\", \"write\"]", true), ("[\"write\"]", false)] {
        // Four bytes read, then four written to each output channel: eight written in all.
        fs::write(&policy, format!("schema = 2\nprofile = \"local-v1\"\n[bindings]\nusing = \"terminal\"\n[grants.terminal]\nkind = \"console\"\nactions = {actions}\nlimits = {{ maximum_write_bytes = 8 }}\n")).unwrap();
        let mut reference = Command::new(env!("CARGO_BIN_EXE_rava"));
        reference
            .arg("reference")
            .arg("--grants")
            .arg(&policy)
            .arg("--manifest")
            .arg(&manifest)
            .env("RAVA_STANDARD_LIBRARY", &library);
        let mut built = Command::new(&exe);
        built.arg("--grants").arg(&policy);
        for command in [reference, built] {
            let result = feed(command, &input);
            if succeeds {
                assert_eq!(result.status.code(), Some(0), "{result:?}");
                assert_eq!(result.stdout, input);
                assert_eq!(result.stderr, input);
            } else {
                // Standard input is refused, so nothing is read and nothing is written.
                assert_eq!(result.status.code(), Some(1), "{result:?}");
                assert!(result.stdout.is_empty(), "{result:?}");
            }
        }
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn transferred_bytes_remain_in_publication_faults() {
    let f = strings::Fixture::new();
    for reading in [true, false] {
        let (open, operation, close) = if reading {
            (
                "input",
                "call IO.read bytes(from: owner, maximum: 4, wait: IO.Wait.Unbounded)",
                "reader(reader: owner)",
            )
        } else {
            (
                "output",
                "call IO.write bytes(content: call encode utf8(from: \"1234\"), to: owner, wait: IO.Wait.Unbounded)",
                "writer(writer: owner)",
            )
        };
        let source = format!(
            "import Rava.Console as Terminal\nimport Rava.IO as IO\ndef main(using console of Console) ret Unit requires [FileRead, FileWrite, Network, Console, State] =\n  when call Terminal.standard {open}(using: console)\n    is perfect with owner then\n      let result be {operation}\n      let handled be when result\n        is anything then\n          yield ()\n      let closed be call IO.close {close}\n      return when closed\n        is anything then\n          yield handled\n    is anything then\n      return ()\n"
        );
        let p = f.program(&source);
        for values in [false, true] {
            let mut found = false;
            let mut success = false;
            for limit in 1..700 {
                let (h, g, fixture) = memory();
                let mut config = rava_reference::Config::default();
                if values {
                    config.runtime.values = limit;
                } else {
                    config.runtime.steps = Some(limit as u64);
                }
                match rava_reference::execute_with_host(&p, config, h, vec![g]) {
                    Ok(_) => {
                        success = true;
                        break;
                    }
                    Err(e) => {
                        let m = e.to_string();
                        if m.contains("result publication failed") {
                            assert!(m.contains("transferred 4 bytes"), "{m}");
                            assert!(
                                m.contains(if values {
                                    "live managed values"
                                } else {
                                    "execution step"
                                }),
                                "{m}"
                            );
                            if !reading {
                                assert_eq!(fixture.output(Channel::Output), b"1234");
                            }
                            found = true;
                        }
                    }
                }
            }
            assert!(
                found && success,
                "reading={reading} values={values} found={found} success={success}"
            );
        }
    }
}
