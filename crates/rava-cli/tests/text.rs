//! Native and reference Text boundaries, with case-local executable cleanup.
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
            "rava-text-{}-{}",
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
fn structured_text_native_reference_and_small_heap() {
    let cases = [
        (
            include_str!("../../../examples/native/text-plain.rava"),
            "Olá, Lina!\n",
            32768,
        ),
        (
            include_str!("../../../examples/native/text-structured.rava"),
            "perfect(\"Your report is ready\\n\\nThree sections checked.\")\n",
            32768,
        ),
        (
            include_str!("../../../examples/native/text-compose.rava"),
            "perfect(\"Olá\\n\\nHello\")\n",
            32768,
        ),
        (
            "def main() ret Outcome of Text because TextIssue =\n  return call make text(content: [], language: \"en-a\", annotations: [], provenance: [])\n",
            "imperfect(TextIssue.InvalidLanguage)\n",
            32768,
        ),
        (
            "def main() ret String =\n  let content be text\"retained\"\n  let result be repeat with state be 0\n    when state\n      is 1000 then\n        finish with content\n      otherwise\n        next with state + 1\n  return call plain text(from: result)\n",
            "retained\n",
            32768,
        ),
        (
            "def carry(value of Text, count of Int) ret Text =\n  return when count == 0 then value otherwise call carry(value: value, count: count - 1)\ndef main() ret String =\n  let doc be text\"tail\"\n  let f be function () ret Text =\n    return doc\n  return call plain text(from: call carry(value: call f(), count: 1000))\n",
            "tail\n",
            32768,
        ),
    ];
    for (source, expected, heap) in cases {
        let c = Case::new(source);
        let binary = c.0.join("program");
        success(c.command("build").arg("-o").arg(&binary).output().unwrap());
        let reference = success(
            c.command("reference")
                .env("RAVA_MAX_HEAP_BYTES", heap.to_string())
                .output()
                .unwrap(),
        );
        let native = success(
            Command::new(&binary)
                .env("RAVA_MAX_HEAP_BYTES", heap.to_string())
                .output()
                .unwrap(),
        );
        assert_eq!(native, expected.as_bytes(), "{source}");
        assert_eq!(native, reference, "{source}");
    }
}

#[test]
fn module_text_functions_keep_nominal_identity() {
    let c = Case::new(include_str!(
        "../../../examples/packages/structured-text/app.rava"
    ));
    fs::write(
        c.0.join("app.rava"),
        include_str!("../../../examples/packages/structured-text/app.rava"),
    )
    .unwrap();
    fs::write(
        c.0.join("document.rava"),
        include_str!("../../../examples/packages/structured-text/document.rava"),
    )
    .unwrap();
    fs::write(
        c.0.join("rava.toml"),
        include_str!("../../../examples/packages/structured-text/rava.toml"),
    )
    .unwrap();
    let command = |action: &str| {
        let mut c1 = Command::new(env!("CARGO_BIN_EXE_rava"));
        c1.arg(action).arg("--manifest").arg(c.0.join("rava.toml"));
        c1
    };
    let reference = success(command("reference").output().unwrap());
    let binary = c.0.join("program");
    success(command("build").arg("-o").arg(&binary).output().unwrap());
    let native = success(Command::new(binary).output().unwrap());
    assert_eq!(native, b"undHello from a module\n");
    assert_eq!(native, reference);
}

#[test]
fn text_cells_and_captures_preserve_managed_descendants() {
    let c = Case::new(
        r#"domain TextCells
def main(using state of State) ret String requires [State] =
  let cell be call new cell(value: text"first", using: state)
  let change be function () ret Text requires [State] =
    perform call write cell(to: cell, value: call make plain text(from: "retained"))
    return call read cell(from: cell)
  let value be call change()
  return call plain text(from: value)
"#,
    );
    fs::write(c.0.join("rava.toml"),"[project]\nname='text-cells'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants.state]\nkind='state'\nmaximum_cells=8\n[modules]\nTextCells='main.rava'\n").unwrap();
    let command = |action: &str| {
        let mut c1 = Command::new(env!("CARGO_BIN_EXE_rava"));
        c1.arg(action).arg("--manifest").arg(c.0.join("rava.toml"));
        c1
    };
    let reference = success(
        command("reference")
            .args(["--grant", "using=state"])
            .env("RAVA_MAX_HEAP_BYTES", "32768")
            .output()
            .unwrap(),
    );
    let native = success(
        command("run")
            .args(["--grant", "using=state"])
            .env("RAVA_MAX_HEAP_BYTES", "32768")
            .output()
            .unwrap(),
    );
    assert_eq!(native, b"retained\n");
    assert_eq!(native, reference);
}
