//! Rava.Environment on both engines (Design 54, "Selected environment";
//! Design 112, WP06 and WP07 increment 2). A launch captures only the selected
//! names, once, and a program reads them through an EnvironmentGrant. Language
//! 0.2 is not active yet, so the programs compile through the library under that
//! profile and run through the reference engine's entry points and a built
//! executable's own launch.
#![cfg(unix)]
use rava_compiler::standard::StandardContext;
use rava_core::LanguageProfile;
use rava_host::{EnvironmentRequest, Host, IOWorkPolicy, RELEASE_CLEANUP_GRACE};
use rava_source::{SourceLimit, SourceStore};
use std::{
    ffi::OsStr,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

/// Reads a present, an empty, an unset and a non-UTF-8 selected name, an
/// unselected name and a malformed name.
const PROGRAM: &str = "domain App
import Rava.Environment as Environment
def issue name(of issue of Environment.EnvironmentIssue) ret String =
  return when issue
    is Environment.EnvironmentIssue.Denied then
      yield \"denied\"
    is Environment.EnvironmentIssue.InvalidName then
      yield \"invalid name\"
    is Environment.EnvironmentIssue.InvalidEncoding then
      yield \"invalid encoding\"
def describe(named name of String, using settings of Environment.EnvironmentGrant) ret String requires [Environment] =
  return when call Environment.environment value(named: name, using: settings)
    is perfect with found then
      yield when found
        is present with text then
          yield call concatenate(left: \"=\", right: text)
        is absent then
          yield \"absent\"
    is imperfect with issue then
      yield call issue name(of: issue)
def main(settings of Environment.EnvironmentGrant) ret List of String requires [Environment] =
  return [call describe(named: \"APP_MODE\", using: settings), call describe(named: \"APP_EMPTY\", using: settings), call describe(named: \"APP_UNSET\", using: settings), call describe(named: \"APP_BYTES\", using: settings), call describe(named: \"APP_OTHER\", using: settings), call describe(named: \"9BAD\", using: settings)]
";
const EXPECTED: &str =
    "[\"=production\", \"=\", \"absent\", \"invalid encoding\", \"denied\", \"invalid name\"]\n";
const MANIFEST: &str = "[grants.settings]\nkind = \"environment\"\nnames = [\"APP_MODE\", \"APP_EMPTY\", \"APP_UNSET\", \"APP_BYTES\"]\nmaximum_bytes = 64\n";

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-environment-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self { root, bundle }
    }
    fn compile(
        &self,
        text: &str,
        profile: LanguageProfile,
    ) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
        let source = SourceStore::default()
            .add("environment.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.bundle).with_profile(profile),
        )
    }
    fn executable(&self, program: &rava_core::VerifiedProgram) -> PathBuf {
        let profile = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let executable = self.root.join("environment-program");
        rava_codegen::build(
            program,
            &executable,
            &rava_codegen::Toolchain {
                clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
                runtime: profile.join("librava_runtime.a"),
            },
        )
        .unwrap();
        executable
    }
    fn launch(&self, executable: &Path, manifest: &str, mapping: &str) -> Output {
        let path = self.root.join("rava.toml");
        fs::write(&path, manifest).unwrap();
        Command::new(executable)
            .arg("--manifest")
            .arg(&path)
            .args(["--grant", mapping])
            .env("APP_MODE", "production")
            .env("APP_EMPTY", "")
            .env_remove("APP_UNSET")
            .env("APP_BYTES", OsStr::from_bytes(b"\xff\xfe"))
            .env("APP_OTHER", "not selected")
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn request() -> EnvironmentRequest {
    EnvironmentRequest {
        name: "settings".into(),
        names: ["APP_MODE", "APP_EMPTY", "APP_UNSET", "APP_BYTES"]
            .map(String::from)
            .to_vec(),
        maximum_bytes: 64,
    }
}

#[test]
fn the_reference_engine_reads_a_selected_snapshot() {
    let fixture = Fixture::new();
    let program = fixture.compile(PROGRAM, LanguageProfile::V0_2).unwrap();
    let mut host = Host::memory();
    host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    let grant = host
        .environment_grant_with(
            request(),
            &[
                ("APP_MODE".into(), Some(b"production".to_vec())),
                ("APP_EMPTY".into(), Some(Vec::new())),
                ("APP_BYTES".into(), Some(vec![0xff, 0xfe])),
                ("APP_OTHER".into(), Some(b"not selected".to_vec())),
            ],
        )
        .unwrap();
    let result =
        rava_reference::execute_with_host(&program, Default::default(), host, vec![grant]).unwrap();
    assert_eq!(result.output, EXPECTED);
}

#[test]
fn a_built_executable_captures_its_selected_names_at_launch() {
    let fixture = Fixture::new();
    let program = fixture.compile(PROGRAM, LanguageProfile::V0_2).unwrap();
    let executable = fixture.executable(&program);
    let output = fixture.launch(&executable, MANIFEST, "settings=settings");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), EXPECTED);
    // The allowance counts present values' bytes: "production" (10) and the
    // two invalid bytes fit in 12, and 11 fails installation before entry.
    let fits = MANIFEST.replace("maximum_bytes = 64", "maximum_bytes = 12");
    assert!(
        fixture
            .launch(&executable, &fits, "settings=settings")
            .status
            .success()
    );
    // A native launch reports E_GRANT failures with status 1; the message
    // names the limit and never the value.
    let over = MANIFEST.replace("maximum_bytes = 64", "maximum_bytes = 11");
    let output = fixture.launch(&executable, &over, "settings=settings");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(
        message.contains("environment value bytes") && !message.contains("production"),
        "{message}"
    );
    // A credential name, an unknown field or a wrong-kind mapping is refused
    // before anything is captured.
    for manifest in [
        format!(
            "{}[grants.service]\nkind = \"provider\"\ncredential_env = \"APP_MODE\"\n",
            MANIFEST
        ),
        MANIFEST.replace(
            "maximum_bytes = 64",
            "maximum_bytes = 64\nprefix = \"APP_\"",
        ),
        "[grants.settings]\nkind = \"clock\"\n".into(),
    ] {
        let output = fixture.launch(&executable, &manifest, "settings=settings");
        assert_eq!(output.status.code(), Some(1), "{manifest}");
        assert!(output.stdout.is_empty(), "{manifest}");
    }
}

#[test]
fn the_reference_launch_installs_environment_selections() {
    let fixture = Fixture::new();
    let program = fixture.compile(PROGRAM, LanguageProfile::V0_2).unwrap();
    let selected = rava_host::launch_selections(
        MANIFEST,
        &fixture.root,
        &["settings=settings".into()],
        &[(
            "settings".into(),
            "Rava.Environment.EnvironmentGrant".into(),
        )],
    )
    .unwrap();
    // The test process's own environment has none of these names set.
    for name in ["APP_MODE", "APP_EMPTY", "APP_UNSET", "APP_BYTES"] {
        assert!(std::env::var_os(name).is_none(), "{name}");
    }
    let result = rava_reference::execute_with_selections_and_arguments(
        &program,
        Default::default(),
        selected,
        &[],
    )
    .unwrap();
    assert_eq!(
        result.output,
        "[\"absent\", \"absent\", \"absent\", \"absent\", \"denied\", \"invalid name\"]\n"
    );
}

#[test]
fn language_0_1_cannot_import_rava_environment() {
    let fixture = Fixture::new();
    let error = fixture.compile(PROGRAM, LanguageProfile::V0_1).unwrap_err();
    let messages = error
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.to_string())
        .collect::<Vec<_>>();
    assert!(
        messages
            .iter()
            .any(|message| message == "`Rava.Environment` needs language 0.0.2."),
        "{messages:?}"
    );
}

#[test]
fn a_program_cannot_forge_read_or_compare_an_environment_grant() {
    let fixture = Fixture::new();
    let header = "domain App\nimport Rava.Environment as Environment\n";
    for body in [
        "def main() ret Bool requires [Environment] =\n  let forged be Environment.EnvironmentGrant {_storage: 0}\n  return true\n",
        "def main(settings of Environment.EnvironmentGrant) ret Int requires [Environment] =\n  return settings._storage\n",
        "def main(settings of Environment.EnvironmentGrant) ret Bool requires [Environment] =\n  return settings == settings\n",
        // A same-spelled project type cannot stand in for the grant.
        "type EnvironmentGrant has\n  storage of Int\ndef main() ret Bool requires [Environment] =\n  let fake be EnvironmentGrant {storage: 0}\n  return when call Environment.environment value(named: \"APP_MODE\", using: fake)\n    is perfect with _ then\n      yield true\n    is imperfect with _ then\n      yield false\n",
    ] {
        let text = format!("{header}{body}");
        assert!(
            fixture.compile(&text, LanguageProfile::V0_2).is_err(),
            "{text}"
        );
    }
}
