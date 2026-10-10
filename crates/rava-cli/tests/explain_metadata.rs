use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new(source: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-explain-metadata-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let fixture = Self { root };
        rava_stdlib::write_payload(&fixture.root.join("standard")).unwrap();
        fs::write(fixture.root.join("source.rava"), source).unwrap();
        fixture
    }
    fn explain(&self, metadata: bool, manifest: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") {
                command.env_remove(key);
            }
        }
        command
            .arg("explain")
            .arg("--json")
            .env("RAVA_STANDARD_LIBRARY", self.root.join("standard"));
        if manifest {
            command.arg("--manifest").arg(self.root.join("rava.toml"));
        } else {
            command.arg(self.root.join("source.rava"));
        }
        if metadata {
            command.arg("--metadata");
        }
        command.output().unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn value(output: &Output) -> Value {
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&output.stdout)))
}
fn retains_semantics(ordinary: Value, mut requested: Value) {
    assert!(ordinary.get("functions").is_some());
    assert!(ordinary.get("tooling_metadata").is_none());
    let object = requested.as_object_mut().unwrap();
    assert!(object.remove("tooling_metadata").is_some());
    assert!(object.remove("diagnostics").is_some());
    assert_eq!(requested, ordinary);
}

#[test]
fn requested_metadata_adds_local_export_to_unchanged_semantic_envelope() {
    let fixture = Fixture::new(
        "domain Checks\n## @rava 1\n## café 🌱\n## @test\ndef private check() ret Bool =\n  return true\ndef main() ret Int =\n  return 42\n",
    );
    let ordinary = fixture.explain(false, false);
    let requested = fixture.explain(true, false);
    assert!(ordinary.status.success());
    assert!(requested.status.success());
    let requested = value(&requested);
    assert_eq!(
        requested["tooling_metadata"]["tests"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        requested["tooling_metadata"]["tests"][0]["symbol"]["key"]["name"],
        serde_json::json!(["private check"])
    );
    assert!(requested["diagnostics"].as_array().unwrap().is_empty());
    retains_semantics(value(&ordinary), requested);
}

#[test]
fn malformed_attachment_preserves_verified_semantics_and_reports_null_metadata() {
    let fixture = Fixture::new(
        "domain Checks\n## @rava 1\n## @unknown directive\ndef main() ret Int =\n  return 42\n",
    );
    let ordinary = fixture.explain(false, false);
    let requested = fixture.explain(true, false);
    assert!(ordinary.status.success());
    assert_eq!(requested.status.code(), Some(1));
    let requested = value(&requested);
    assert_eq!(requested["verified"], true);
    assert!(requested["tooling_metadata"].is_null());
    assert_eq!(requested["diagnostics"][0]["code"], "E_METADATA");
    assert_eq!(requested["diagnostics"][0]["labels"][0]["line"], 3);
    retains_semantics(value(&ordinary), requested);
}

#[test]
fn manifest_metadata_preserves_linked_semantics_without_writing_a_lock() {
    let fixture = Fixture::new(
        "domain Checks\nimport Model as M\ndef main() ret Int =\n  return call M.answer()\n",
    );
    fs::write(
        fixture.root.join("model.rava"),
        "domain Model\n## @rava 1\n## The answer.\npublic def answer() ret Int =\n  return 42\n",
    )
    .unwrap();
    fs::write(fixture.root.join("rava.toml"), "[project]\nname='example'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nChecks='source.rava'\nModel='model.rava'\n").unwrap();
    let ordinary = fixture.explain(false, true);
    let requested = fixture.explain(true, true);
    assert!(ordinary.status.success(), "{ordinary:?}");
    assert!(requested.status.success(), "{requested:?}");
    let requested = value(&requested);
    assert!(
        requested["tooling_metadata"]["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["key"]["name"] == serde_json::json!(["answer"]))
    );
    retains_semantics(value(&ordinary), requested);
    assert!(!fixture.root.join("rava.lock").exists());
}

#[test]
fn compilation_failure_does_not_invent_verified_semantic_fields() {
    let fixture = Fixture::new("def main() ret Int =\n  return absent\n");
    let requested = fixture.explain(true, false);
    assert_eq!(requested.status.code(), Some(1));
    let requested = value(&requested);
    assert!(requested["tooling_metadata"].is_null());
    assert!(requested.get("functions").is_none());
    assert!(!requested["diagnostics"].as_array().unwrap().is_empty());
}
