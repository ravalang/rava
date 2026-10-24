//! Shared fixture for `Rava.String`'s both-engine tests (Design 72): one
//! payload per fixture, programs compiled once and run on the reference
//! engine and as a native executable, and Rava literal builders.
use rava_compiler::standard::StandardContext;
use rava_core::LanguageProfile;
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

pub struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
    profile: LanguageProfile,
}
impl Fixture {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-string-text-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self {
            root,
            bundle,
            profile: LanguageProfile::V0_2,
        }
    }
    pub fn with_profile(mut self, profile: LanguageProfile) -> Self {
        self.profile = profile;
        self
    }
    pub fn program(&self, text: &str) -> rava_core::VerifiedProgram {
        let source = SourceStore::default()
            .add("strings.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.bundle).with_profile(self.profile),
        )
        .unwrap_or_else(|error| panic!("{text}\n{:#?}", error.diagnostics))
    }
    pub fn reference(
        &self,
        text: &str,
        config: rava_reference::Config,
    ) -> Result<rava_reference::Execution, String> {
        rava_reference::execute(&self.program(text), config).map_err(|error| format!("{error:?}"))
    }
    /// The output, or the failure text, of the reference engine with
    /// `config` and of a built executable with `environment`.
    pub fn both(
        &self,
        text: &str,
        config: rava_reference::Config,
        environment: &[(&str, &str)],
    ) -> [Result<String, String>; 2] {
        let program = self.program(text);
        let reference = rava_reference::execute(&program, config)
            .map(|execution| execution.output)
            .map_err(|error| format!("{error:?}"));
        static BUILDS: AtomicU64 = AtomicU64::new(0);
        let profile = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let executable = self.root.join(format!(
            "string-program-{}",
            BUILDS.fetch_add(1, Ordering::Relaxed)
        ));
        rava_codegen::build(
            &program,
            &executable,
            &rava_codegen::Toolchain {
                clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
                runtime: profile.join("librava_runtime.a"),
            },
        )
        .unwrap();
        let output = Command::new(&executable)
            .envs(environment.iter().copied())
            .output()
            .unwrap();
        let native = if output.status.success() {
            Ok(String::from_utf8(output.stdout).unwrap())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        };
        [reference, native]
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A Rava String literal for `text`.
pub fn literal(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == ' ' || c.is_ascii_graphic() => out.push(c),
            c => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
        }
    }
    out.push('"');
    out
}
pub fn list(items: &[&str]) -> String {
    let items = items.iter().map(|item| literal(item)).collect::<Vec<_>>();
    format!("[{}]", items.join(", "))
}
pub fn option(value: Option<&str>) -> String {
    value.map_or("absent".into(), |value| {
        format!("present with {}", literal(value))
    })
}
pub fn call(operation: &str, arguments: &[(&str, &str)]) -> String {
    let arguments = arguments
        .iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>();
    format!("call Strings.{operation}({})", arguments.join(", "))
}
pub fn equal(actual: String, expected: String) -> String {
    format!("({actual}) == ({expected})")
}
pub fn index(value: usize) -> String {
    format!("call index(value: {value})")
}
pub fn range(start: usize, until: usize) -> String {
    format!(
        "Strings.ScalarRange {{start: {}, until: {}}}",
        index(start),
        index(until)
    )
}

/// Run `cases`, each a label and a Rava Bool expression, as one program on
/// both engines, and report every label whose expression is not true.
pub fn checks(fixture: &Fixture, definitions: &str, cases: &[(String, String)]) {
    let expressions = cases
        .iter()
        .map(|(_, expression)| format!("    {expression}"))
        .collect::<Vec<_>>();
    let text = format!(
        "domain App\nimport Rava.String as Strings\n{definitions}\ndef main() ret List of Bool =\n  return [\n{}\n  ]\n",
        expressions.join(",\n")
    );
    let expected = format!("[{}]\n", vec!["true"; cases.len()].join(", "));
    for (engine, result) in
        ["reference", "native"]
            .into_iter()
            .zip(fixture.both(&text, Default::default(), &[]))
    {
        let output = result.unwrap_or_else(|failure| panic!("{engine}: {failure}"));
        if output != expected {
            let values = output
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(", ")
                .collect::<Vec<_>>();
            let failed = cases
                .iter()
                .enumerate()
                .filter(|(position, _)| values.get(*position) != Some(&"true"))
                .map(|(_, (label, _))| label.as_str())
                .collect::<Vec<_>>();
            panic!(
                "{engine}: {} of {} cases failed: {failed:#?}",
                failed.len(),
                cases.len()
            );
        }
    }
}

/// Each engine failed, naming `resource`.
pub fn refused(results: [Result<String, String>; 2], resource: &str) {
    for result in results {
        let failure = result.expect_err(resource);
        assert!(failure.contains(resource), "{resource}: {failure}");
    }
}
