use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

const MAIN: &str = "domain App\nimport Rava.String as S\ndef main() ret Nat =\n  return call S.grapheme count(of: \"é\")\n";
const MANIFEST: &str = "[project]\nname='standard-cli'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[standard]\nmodules=['Rava.String']\n[modules]\nApp='app.rava'\n";
struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-cli-standard-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let bundle = root.join("library");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self { root, bundle }
    }
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join(name);
        fs::write(&path, text).unwrap();
        path
    }
    fn command(&self, action: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .arg(action)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle);
        command
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn error(output: Output, code: &str) -> Value {
    assert!(!output.status.success());
    let value: Value = serde_json::from_slice(&output.stderr)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&output.stderr)));
    assert!(
        value["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == code),
        "{value}"
    );
    value
}

#[test]
fn standalone_package_reference_and_explanation_share_real_standard_sources() {
    let f = Fixture::new();
    let app = f.file("app.rava", MAIN);
    success(f.command("check").arg(&app).output().unwrap());
    assert_eq!(
        success(f.command("reference").arg(&app).output().unwrap()).stdout,
        b"1\n"
    );
    let standalone: Value = serde_json::from_slice(
        &success(
            f.command("explain")
                .arg(&app)
                .arg("--json")
                .output()
                .unwrap(),
        )
        .stdout,
    )
    .unwrap();
    let manifest = f.file("rava.toml", MANIFEST);
    success(
        f.command("check")
            .arg("--manifest")
            .arg(&manifest)
            .output()
            .unwrap(),
    );
    assert_eq!(
        success(
            f.command("reference")
                .arg("--manifest")
                .arg(&manifest)
                .output()
                .unwrap()
        )
        .stdout,
        b"1\n"
    );
    let package: Value = serde_json::from_slice(
        &success(
            f.command("explain")
                .arg("--manifest")
                .arg(&manifest)
                .arg("--json")
                .output()
                .unwrap(),
        )
        .stdout,
    )
    .unwrap();
    let wrapper = fs::canonicalize(f.bundle.join("Rava/String.rava")).unwrap();
    for data in [standalone, package] {
        assert!(
            data["sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|source| source["source"] == wrapper.to_string_lossy().as_ref()),
            "{data}"
        );
        assert!(
            data["calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|call| call["definition"]["source"] == wrapper.to_string_lossy().as_ref()),
            "{data}"
        );
    }
    assert!(!f.root.join("rava.lock").exists());
}

#[test]
fn direct_standard_formatting_refuses_publication_even_when_already_formatted() {
    let f = Fixture::new();
    let installed = f.bundle.join("Rava/String.rava");
    let original = fs::read(&installed).unwrap();
    let mut paths = vec![installed.clone(), f.bundle.join("Rava/../Rava/String.rava")];
    #[cfg(unix)]
    {
        let hard = f.root.join("hard.rava");
        let symbolic = f.root.join("symbolic.rava");
        fs::hard_link(&installed, &hard).unwrap();
        std::os::unix::fs::symlink(&installed, &symbolic).unwrap();
        paths.extend([hard, symbolic]);
    }
    for path in &paths {
        success(
            f.command("format")
                .arg(path)
                .arg("--check")
                .output()
                .unwrap(),
        );
        assert_eq!(
            success(
                f.command("format")
                    .arg(path)
                    .arg("--stdout")
                    .output()
                    .unwrap()
            )
            .stdout,
            original
        );
        let diagnostic = error(
            f.command("format")
                .arg(path)
                .arg("--json")
                .output()
                .unwrap(),
            "E_IO",
        );
        assert!(diagnostic.to_string().contains("read-only"));
        assert_eq!(fs::read(&installed).unwrap(), original);
    }
    fs::write(
        &installed,
        String::from_utf8(original.clone())
            .unwrap()
            .replace("public def scalar count(", "public def scalar count( "),
    )
    .unwrap();
    let dirty = fs::read(&installed).unwrap();
    for path in paths {
        error(
            f.command("format")
                .arg(path)
                .arg("--json")
                .output()
                .unwrap(),
            "E_STANDARD_LIBRARY",
        );
        assert_eq!(fs::read(&installed).unwrap(), dirty);
    }
}

#[test]
fn stdin_filepath_is_pure_text_even_for_missing_or_tampered_standard_paths() {
    let f = Fixture::new();
    fs::write(f.bundle.join("catalog.json"), "tampered").unwrap();
    let installed = f.bundle.join("Rava/String.rava");
    let before = fs::read(&installed).unwrap();
    for path in [installed.clone(), f.bundle.join("missing.rava")] {
        let mut child = f
            .command("format")
            .arg("--stdin-filepath")
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"def main( ) ret Int =\n    return 42\n")
            .unwrap();
        assert_eq!(
            success(child.wait_with_output().unwrap()).stdout,
            b"def main() ret Int =\n  return 42\n"
        );
        assert_eq!(fs::read(&installed).unwrap(), before);
    }
}

#[test]
fn package_formatting_publishes_only_project_files() {
    let f = Fixture::new();
    let manifest = f.file("rava.toml", MANIFEST);
    let app = f.file(
        "app.rava",
        &MAIN
            .replace("def main()", "def main( )")
            .replace("  return", "    return"),
    );
    let installed = f.bundle.join("Rava/String.rava");
    let before = fs::read(&installed).unwrap();
    let check = f
        .command("format")
        .arg("--manifest")
        .arg(&manifest)
        .args(["--check", "--json"])
        .output()
        .unwrap();
    assert!(!check.status.success());
    let data: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(data["modules"], 1);
    assert_eq!(data["changed"].as_array().unwrap().len(), 1);
    success(
        f.command("format")
            .arg("--manifest")
            .arg(&manifest)
            .output()
            .unwrap(),
    );
    assert_eq!(fs::read_to_string(app).unwrap(), MAIN);
    assert_eq!(fs::read(installed).unwrap(), before);
}

#[test]
fn imported_diagnostics_use_original_unicode_crlf_bytes() {
    let f = Fixture::new();
    let manifest = f.file("rava.toml", &format!("{MANIFEST}Helper='helper.rava'\n"));
    f.file(
        "app.rava",
        "domain App\nimport Helper as H\ndef main() ret Nat =\n  return call H.count()\n",
    );
    let text = "domain Helper\r\n# café 🌱\r\nimport Rava.String as S\r\npublic def count() ret Nat =\r\n  return call S.scalar count(of: true)\r\n";
    let helper = f.file("helper.rava", text);
    let data = error(
        f.command("check")
            .arg("--manifest")
            .arg(manifest)
            .arg("--json")
            .output()
            .unwrap(),
        "E_TYPE",
    );
    let diagnostic = data["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "E_TYPE")
        .unwrap();
    assert_eq!(
        diagnostic["source"],
        fs::canonicalize(helper).unwrap().to_string_lossy().as_ref()
    );
    let label = diagnostic["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["primary"] == true)
        .unwrap();
    assert_eq!(label["start"], text.find("true").unwrap());
    assert_eq!(label["end"], text.find("true").unwrap() + 4);
    assert_eq!(label["line"], 5);
}

#[test]
fn both_engines_report_public_string_faults_at_real_wrapper_bytes() {
    let f = Fixture::new();
    let secret = "unreported-input-marker";
    let cases = [
        (
            "grapheme count",
            "Nat",
            format!("of: \"{secret}e{}\"", "\u{301}".repeat(2048)),
            "RAVA_MAX_STEPS",
            "3000",
            "_rava_string_grapheme_count",
        ),
        (
            "normalize string",
            "String",
            format!(
                "from: \"{secret}{}\", form: S.NormalizationForm.NFKD",
                "\u{fdfa}".repeat(256)
            ),
            "RAVA_MAX_HEAP_BYTES",
            "4096",
            "_rava_string_normalize_string",
        ),
    ];
    let wrapper = fs::canonicalize(f.bundle.join("Rava/String.rava")).unwrap();
    let wrapper_text = fs::read_to_string(&wrapper).unwrap();
    for (name, result, arguments, variable, limit, intrinsic) in cases {
        let app = f.file("fault.rava", &format!("import Rava.String as S\ndef main() ret {result} =\n  return call S.{name}({arguments})\n"));
        success(f.command("check").arg(&app).output().unwrap());
        for engine in ["reference", "run"] {
            let output = f
                .command(engine)
                .arg(&app)
                .arg("--json")
                .env(variable, limit)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(70),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let data = error(
                output,
                if engine == "reference" {
                    "E_RUNTIME"
                } else {
                    "E_HOST_RUNTIME"
                },
            );
            assert_eq!(
                data["diagnostics"][0]["explanation"]["reason"],
                "runtime.limit"
            );
            let diagnostic = &data["diagnostics"][0];
            assert_eq!(
                diagnostic["source"],
                wrapper.to_string_lossy().as_ref(),
                "{data}"
            );
            let label = &diagnostic["labels"][0];
            let start = label["start"].as_u64().unwrap() as usize;
            let end = label["end"].as_u64().unwrap() as usize;
            assert!(wrapper_text[start..end].contains(intrinsic), "{data}");
            assert_eq!(label["revision"], 0);
            assert!(
                diagnostic["explanation"]["facts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|fact| fact["value"]["kind"] == "operation"
                        && fact["value"]["name"] == name),
                "{data}"
            );
            assert!(!data.to_string().contains(secret));
        }
    }
}
