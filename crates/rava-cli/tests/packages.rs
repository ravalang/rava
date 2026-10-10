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
            "rava-cli-package-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("rava.toml"),"[project]\nname='cli'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nModel='model.rava'\nApp='app.rava'\n").unwrap();
        fs::write(path.join("model.rava"),"domain Model\nlet base be 40\npublic type Item has\n  value of Int\npublic def item() ret Item =\n  return Item {value: base + 2}\n").unwrap();
        fs::write(path.join("app.rava"),"domain App\nimport Model as M\ndef main() ret Int =\n  let f be function M.item\n  let item be call f()\n  return item.value\n").unwrap();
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
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn success(o: Output) -> Output {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o
}
#[test]
fn manifest_native_reference_and_lock_lifecycle() {
    let f = Fixture::new();
    success(f.command("check", &[]));
    let reference = success(f.command("reference", &[]));
    assert_eq!(reference.stdout, b"42\n");
    let native = success(f.command("run", &[]));
    assert_eq!(native.stdout, reference.stdout);
    let executable = f.0.join("app");
    success(f.command(
        "build",
        &["--entry", "App.main", "-o", executable.to_str().unwrap()],
    ));
    assert_eq!(
        success(Command::new(&executable).output().unwrap()).stdout,
        reference.stdout
    );
    let missing = f.command("check", &["--locked", "--json"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("E_LOCK_MISSING"));
    success(f.command("lock", &[]));
    let before = fs::read(f.0.join("rava.lock")).unwrap();
    success(f.command("check", &["--locked"]));
    assert_eq!(before, fs::read(f.0.join("rava.lock")).unwrap());
    fs::write(
        f.0.join("model.rava"),
        fs::read_to_string(f.0.join("model.rava"))
            .unwrap()
            .replace("base be 40", "base be 41"),
    )
    .unwrap();
    let stale = f.command("run", &["--json"]);
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("E_LOCK_STALE"));
    success(f.command("lock", &[]));
    assert_eq!(
        success(f.command("reference", &["--locked"])).stdout,
        b"43\n"
    );
}
#[test]
fn diagnostics_and_explanations_name_original_module() {
    let f = Fixture::new();
    let data: serde_json::Value =
        serde_json::from_slice(&success(f.command("explain", &["--json"])).stdout).unwrap();
    assert!(
        data["functions"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|f| f["blocks"].as_array().unwrap())
            .flat_map(|b| b["instructions"].as_array().unwrap())
            .any(|i| i["source"].as_str().unwrap().ends_with("model.rava"))
    );
    fs::write(
        f.0.join("model.rava"),
        "domain Model\r\npublic def item() ret Int =\r\n  return true\r\n",
    )
    .unwrap();
    let o = f.command("check", &["--json"]);
    assert!(!o.status.success());
    let data: serde_json::Value = serde_json::from_slice(&o.stderr).unwrap();
    assert!(
        data["diagnostics"][0]["source"]
            .as_str()
            .unwrap()
            .ends_with("model.rava")
    );
    assert_eq!(data["diagnostics"][0]["labels"][0]["line"], 3);
}
#[test]
fn markup_checks_and_catalog_explain_current_availability() {
    let f = Fixture::new();
    let path = f.0.join("literal.rava");
    fs::write(
        &path,
        "def main() ret Html =\n  return html\"\"\"<p>data</p>\"\"\"\n",
    )
    .unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .arg("check")
            .arg(&path)
            .arg("--syntax-only")
            .output()
            .unwrap(),
    );
    let o = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("check")
        .arg(&path)
        .arg("--json")
        .output()
        .unwrap();
    success(o);
    let o = success(
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .args(["primitives", "--json"])
            .output()
            .unwrap(),
    );
    let data: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let rows = data["primitives"].as_array().unwrap();
    assert!(rows.len() > 65);
    for name in [
        "parse json",
        "render json",
        "render canonical json",
        "safe url",
        "safe application url",
        "url text",
        "parse html",
        "parse application html",
        "render html",
        "parse markdown",
        "render markdown",
        "markdown to html",
        "markdown to application html",
        "ui text",
        "ui fragment",
        "ui from html",
        "ui to html",
        "render ui",
    ] {
        assert!(rows.iter().any(|p| p["name"] == name
            && p["milestone"] == "M06"
            && p["available"] == true
            && p["diagnostic"] == "E_TYPE"));
    }
    assert!(
        rows.iter()
            .any(|p| p["name"] == "read file" && p["milestone"] == "M05" && p["available"] == true)
    );
}
#[test]
fn imported_generic_variants_and_rules_match_native_reference() {
    let f = Fixture::new();
    fs::write(f.0.join("model.rava"),"domain Model\nlet threshold be 40\npublic type Box with any T has\n  value of T\npublic type Choice with any T is either\n  Yes with T\n  or No\npublic def identity with any T(value of T) ret T =\n  return value\npublic rule enough for Int =\n  it >= threshold\n").unwrap();
    fs::write(f.0.join("app.rava"),"domain App\nimport Model as M\ndef main() ret Int =\n  let box as M.Box of (Int) be M.Box {value: 42}\n  let value as M.Choice of (Int) be M.Choice.Yes with box.value\n  return when value\n    is M.Choice.Yes with value then\n      let f be function M.identity\n      yield when value satisfies M.enough then call f(value: value) otherwise 0\n    is M.Choice.No then\n      yield 0\n").unwrap();
    let reference = success(f.command("reference", &[]));
    assert_eq!(reference.stdout, b"42\n");
    assert_eq!(success(f.command("run", &[])).stdout, reference.stdout);
}

#[test]
fn lock_holder_process() {
    let Some(root) = std::env::var_os("RAVA_TEST_LOCK_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let guard = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".rava.lock.guard"))
        .unwrap();
    guard.try_lock().unwrap();
    fs::write(root.join("writer-ready"), "held").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(30));
}

#[test]
fn killed_lock_owner_releases_publication_and_legacy_residue_is_inert() {
    struct Owned(std::process::Child);
    impl Drop for Owned {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let f = Fixture::new();
    let mut owner = Owned(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "lock_holder_process", "--nocapture"])
            .env("RAVA_TEST_LOCK_ROOT", &f.0)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !f.0.join("writer-ready").exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(f.0.join("writer-ready").exists());
    let rejected = f.command("lock", &["--json"]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("E_LOCK_CONFLICT"));
    assert!(!f.0.join("rava.lock").exists());
    owner.0.kill().unwrap();
    owner.0.wait().unwrap();
    fs::write(f.0.join(".rava.lock.pending"), "legacy reservation").unwrap();
    fs::write(
        f.0.join(".rava.lock.pending-orphan"),
        "killed writer output",
    )
    .unwrap();
    success(f.command("lock", &[]));
    success(f.command("check", &["--locked"]));
    assert_eq!(
        fs::read_to_string(f.0.join(".rava.lock.pending")).unwrap(),
        "legacy reservation"
    );
    assert_eq!(
        fs::read_to_string(f.0.join(".rava.lock.pending-orphan")).unwrap(),
        "killed writer output"
    );
}

#[cfg(unix)]
#[test]
fn lock_guard_refuses_links_and_directories() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let guard = f.0.join(".rava.lock.guard");
    let target = f.0.join("foreign");
    fs::write(&target, "preserved").unwrap();
    symlink(&target, &guard).unwrap();
    assert!(!f.command("lock", &[]).status.success());
    assert_eq!(fs::read_to_string(&target).unwrap(), "preserved");
    fs::remove_file(&guard).unwrap();
    fs::hard_link(&target, &guard).unwrap();
    assert!(!f.command("lock", &[]).status.success());
    fs::remove_file(&guard).unwrap();
    fs::create_dir(&guard).unwrap();
    assert!(!f.command("lock", &[]).status.success());
    assert!(!f.0.join("rava.lock").exists());
}

#[test]
fn syntax_only_and_parse_report_mapped_module_syntax_errors() {
    let f = Fixture::new();
    fs::write(
        f.0.join("model.rava"),
        "domain Model\npublic def item() ret Int =\n  return true\n",
    )
    .unwrap();
    let clean: serde_json::Value =
        serde_json::from_slice(&success(f.command("parse", &["--json"])).stdout).unwrap();
    assert_eq!(
        clean,
        serde_json::json!({"success":true,"syntax_only":true,"modules":2,"diagnostics":[]})
    );
    fs::write(
        f.0.join("rava.toml"),
        fs::read_to_string(f.0.join("rava.toml")).unwrap() + "Broken='broken.rava'\n",
    )
    .unwrap();
    fs::write(
        f.0.join("broken.rava"),
        "domain Broken\ndef main() ret Int =\n  return (1 +",
    )
    .unwrap();
    for (action, args) in [("check", &["--syntax-only"][..]), ("parse", &[][..])] {
        let human = f.command(action, args);
        assert_eq!(human.status.code(), Some(1));
        assert!(human.stdout.is_empty());
        let text = String::from_utf8_lossy(&human.stderr);
        assert!(text.contains("This expression still needs `)`."), "{text}");
        assert!(text.contains("broken.rava · line 3"), "{text}");
        let json = f.command(action, &[args, &["--json"]].concat());
        assert_eq!(json.status.code(), Some(1));
        assert!(json.stdout.is_empty());
        let data: serde_json::Value = serde_json::from_slice(&json.stderr).unwrap();
        assert_eq!(data["success"], false);
        assert_eq!(data["diagnostics"].as_array().unwrap().len(), 1);
        assert_eq!(data["diagnostics"][0]["code"], "E_PARSE");
        assert!(
            data["diagnostics"][0]["source"]
                .as_str()
                .unwrap()
                .ends_with("broken.rava")
        );
        assert_eq!(data["diagnostics"][0]["labels"][0]["line"], 3);
    }
}

#[test]
fn documented_markup_example_lock_is_current() {
    let manifest =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/packages/markup/rava.toml");
    let o = success(
        Command::new(env!("CARGO_BIN_EXE_rava"))
            .args(["check", "--manifest"])
            .arg(&manifest)
            .args(["--locked", "--json"])
            .output()
            .unwrap(),
    );
    assert!(
        o.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let data: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(data["success"], true);
    assert_eq!(data["diagnostics"], serde_json::json!([]));
}
