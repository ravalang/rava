//! Native and reference JSON boundaries, with case-local executable cleanup.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Case(PathBuf);
impl Case {
    fn new(source: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-json-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("main.rava"), source).unwrap();
        Self(path)
    }
    fn command(&self, action: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") {
                c.env_remove(key);
            }
        }
        c.arg(action).arg(self.0.join("main.rava"));
        c
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn success(out: Output) -> Vec<u8> {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
#[test]
fn native_reference_json_agree_after_relocation_with_small_heap() {
    for (source, expected, heap) in [
        (
            "def main() ret String =\n  return call render json(value: json\"\"\"null\"\"\")\n",
            "null\n",
            32 * 1024,
        ),
        (
            "def main() ret String =\n  let v be 42\n  return call render canonical json(value: json\"\"\"{\"z\":${v},\"a\":false}\"\"\")\n",
            "{\"a\":false,\"z\":42}\n",
            32 * 1024,
        ),
        (
            include_str!("../../../examples/native/json.rava"),
            "{\"active\":true,\"exact\":123456789012345678901234567890.125,\"items\":[1,2,3],\"name\":\"Lina\"}\n",
            128 * 1024,
        ),
        (
            "def main() ret String =\n  let result be call parse json(from: \"1e4096\")\n  return when result\n    is perfect with value then\n      yield call render canonical json(value: value)\n    is imperfect with reason then\n      yield \"bad\"\n",
            "1e4096\n",
            1024 * 1024,
        ),
    ] {
        let c = Case::new(source);
        let binary = c.0.join("program");
        success(c.command("build").arg("-o").arg(&binary).output().unwrap());
        let reference = success(
            c.command("reference")
                .env("RAVA_MAX_HEAP_BYTES", heap.to_string())
                .output()
                .unwrap(),
        );
        let moved = c.0.join("relocated");
        fs::rename(binary, &moved).unwrap();
        let native = success(
            Command::new(moved)
                .env("RAVA_MAX_HEAP_BYTES", heap.to_string())
                .output()
                .unwrap(),
        );
        assert_eq!(native, expected.as_bytes());
        assert_eq!(native, reference);
    }
}
#[test]
fn json_to_file_preserves_receipt_and_create_only_behavior() {
    let c = Case::new(include_str!("../../../examples/media/json-file.rava"));
    fs::write(
        c.0.join("rava.toml"),
        include_str!("../../../examples/media/json-file.toml")
            .replace("json-file.rava", "main.rava"),
    )
    .unwrap();
    fs::create_dir(c.0.join("data")).unwrap();
    let manifest = c.0.join("rava.toml");
    let args = [
        "--manifest",
        manifest.to_str().unwrap(),
        "--grant",
        "output=writer",
    ];
    let binary = c.0.join("program");
    success(
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .arg("build")
            .arg("--manifest")
            .arg(&manifest)
            .arg("-o")
            .arg(&binary)
            .output()
            .unwrap(),
    );
    let reference = success(
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .arg("reference")
            .args(args)
            .output()
            .unwrap(),
    );
    assert!(String::from_utf8_lossy(&reference).contains("perfect("));
    let written = fs::read(c.0.join("data/user.json")).unwrap();
    assert_eq!(
        written,
        b"{\"active\":true,\"balance\":12.5,\"name\":\"Lina\"}"
    );
    fs::remove_file(c.0.join("data/user.json")).unwrap();
    let native = success(Command::new(&binary).args(args).output().unwrap());
    assert_eq!(native, reference);
    assert_eq!(fs::read(c.0.join("data/user.json")).unwrap(), written);
    let exists = success(Command::new(binary).args(args).output().unwrap());
    assert_eq!(exists, b"imperfect(FileWriteIssue.AlreadyExists)\n");
}
