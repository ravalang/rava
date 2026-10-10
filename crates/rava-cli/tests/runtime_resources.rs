#![cfg(unix)]
use std::{
    fs,
    os::unix::{ffi::OsStringExt, fs::symlink},
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-m05-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("app.rava"),
            include_str!("../../../examples/runtime/files.rava"),
        )
        .unwrap();
        fs::write(
            path.join("rava.toml"),
            include_str!("../../../examples/runtime/files.toml").replace("files.rava", "app.rava"),
        )
        .unwrap();
        Self(path)
    }
    fn command(&self, action: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .arg(action)
            .arg("--manifest")
            .arg(self.0.join("rava.toml"))
            .args(args)
            .output()
            .unwrap()
    }
    fn launch(&self, binary: &str, args: &[&str]) -> Output {
        Command::new(self.0.join(binary))
            .arg("--manifest")
            .arg(self.0.join("rava.toml"))
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
#[test]
fn native_and_reference_launch_explicit_grants_with_global_initialization() {
    let f = Fixture::new();
    let binary = f.0.join("app");
    ok(f.command("check", &[]));
    ok(f.command("build", &["-o", binary.to_str().unwrap()]));
    assert!(!f.0.join("data").exists());
    assert!(!f.launch("app", &[]).status.success());
    assert!(
        !f.launch(
            "app",
            &["--grant", "input=writer", "--grant", "output=reader"]
        )
        .status
        .success()
    );
    fs::create_dir(f.0.join("data")).unwrap();
    fs::write(f.0.join("data/input.txt"), b"PRIVATE-SENTINEL-2397").unwrap();
    let args = ["--grant", "input=reader", "--grant", "output=writer"];
    let reference = ok(f.command("reference", &args));
    assert_eq!(reference.stdout, b"true\n");
    assert_eq!(fs::read(f.0.join("data/output.txt")).unwrap(), b"updated");
    fs::remove_file(f.0.join("data/output.txt")).unwrap();
    fs::rename(&binary, f.0.join("moved")).unwrap();
    let native = ok(f.launch("moved", &args));
    assert_eq!(native.stdout, reference.stdout);
    assert_eq!(fs::read(f.0.join("data/output.txt")).unwrap(), b"updated");
    assert!(!String::from_utf8_lossy(&native.stderr).contains("PRIVATE-SENTINEL"));
}
#[test]
fn native_launch_invalid_manifest_and_arguments_fail_without_opening_roots() {
    let f = Fixture::new();
    let binary = f.0.join("app");
    ok(f.command("build", &["-o", binary.to_str().unwrap()]));
    let fifo = f.0.join("fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let link = f.0.join("link");
    symlink(f.0.join("rava.toml"), &link).unwrap();
    for path in [&fifo, &link] {
        let result = Command::new(&binary)
            .arg("--manifest")
            .arg(path)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(result.stderr.len() < 4096);
    }
    let result = Command::new(&binary)
        .arg(std::ffi::OsString::from_vec(vec![255]))
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!String::from_utf8_lossy(&result.stderr).contains("panicked"));
    assert!(!f.0.join("data").exists());
}
#[test]
fn memory_cursor_native_matches_reference() {
    let f = Fixture::new();
    for (source, expected) in [
        (
            include_str!("../../../examples/runtime/stream.rava"),
            "perfect(40)\n",
        ),
        (
            include_str!("../../../crates/rava-compiler/tests/fixtures/list-owner-close.rava"),
            "true\n",
        ),
        (
            include_str!("../../../examples/runtime/stream-owners.rava"),
            "true\n",
        ),
    ] {
        fs::write(f.0.join("stream.rava"), source).unwrap();
        for action in ["reference", "run"] {
            let result = ok(Command::new(env!("CARGO_BIN_EXE_rava"))
                .arg(action)
                .arg(f.0.join("stream.rava"))
                .output()
                .unwrap());
            assert_eq!(result.stdout, expected.as_bytes());
        }
    }
}

#[test]
fn affine_collection_native_matches_reference() {
    let f = Fixture::new();
    let source = include_str!("../../../examples/runtime/stream-owners.rava");
    for owners in [
        "call concatenate lists(left: [stream], right: [other])",
        "call append(value: other, to: [stream])",
    ] {
        let text = source
            .replace("[stream, other]", owners)
            .replace(
                "  for each owner in owners",
                "  let count be call size(of: owners)\n  for each owner in owners",
            )
            .replace("  return true", "  return count is 2");
        fs::write(f.0.join("owners.rava"), text).unwrap();
        for action in ["reference", "run"] {
            let result = ok(Command::new(env!("CARGO_BIN_EXE_rava"))
                .arg(action)
                .arg(f.0.join("owners.rava"))
                .output()
                .unwrap());
            assert_eq!(result.stdout, b"true\n");
        }
    }
}
