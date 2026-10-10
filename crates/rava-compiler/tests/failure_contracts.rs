//! Failure remains an ordinary imported record at propagation/ownership boundaries.
use rava_compiler::{package::Package, standard::StandardContext};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture {
    root: PathBuf,
    context: StandardContext,
    next: AtomicU64,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-failure-contracts-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self {
            root,
            context: StandardContext::from_root(bundle),
            next: AtomicU64::new(0),
        }
    }
    fn compile(
        &self,
        source: &str,
    ) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
        let root = self
            .root
            .join(self.next.fetch_add(1, Ordering::Relaxed).to_string());
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("app.rava"),
            format!("domain Application\nimport Rava.Failure as Failures\n{source}"),
        )
        .unwrap();
        fs::write(root.join("rava.toml"), "[project]\nname='failure-contract'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[standard]\nmodules=['Rava.Failure']\n[modules]\nApplication='app.rava'\n").unwrap();
        Package::load_with_context(&root.join("rava.toml"), &self.context)
            .unwrap()
            .compile(None)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn propagation_requires_the_exact_reason_even_when_failure_wraps_it() {
    let errors = Fixture::new().compile("type Issue is either\n  Rejected\ndef original() ret Outcome of Int because Issue =\n  return imperfect with Issue.Rejected\ndef main() ret Outcome of Int because Failures.Failure of (Issue, String) =\n  let value be call original()?\n  return perfect with value\n").unwrap_err();
    use rava_source::diagnostic::{FactValue, Reason};
    let error = errors.iter().find(|error| error.code == "E_TYPE").unwrap();
    let evidence = error.explanation.as_ref().unwrap();
    assert_eq!(evidence.reason, Reason::TypeMismatch);
    assert!(evidence.facts.iter().any(|fact| matches!(&fact.value,
        FactValue::ExpectedType { value, .. } if value == "Rava.Failure.Failure of (Application.Issue, String)")), "{errors:#?}");
    assert!(
        evidence.facts.iter().any(|fact| matches!(&fact.value,
        FactValue::ActualType(value) if value == "Application.Issue")),
        "{errors:#?}"
    );
    assert!(
        evidence.facts.iter().any(|fact| matches!(&fact.value,
        FactValue::TypePath(path) if path == &["Outcome type argument 2"])),
        "{errors:#?}"
    );
}

#[test]
fn imported_failure_inherits_affine_ownership_from_either_field() {
    let fixture = Fixture::new();
    for (fields, values) in [
        (
            "String, Stream of (Int, StreamIssue)",
            "reason: \"typed\", context: stream",
        ),
        (
            "Stream of (Int, StreamIssue), String",
            "reason: stream, context: \"typed\"",
        ),
    ] {
        let source = format!(
            "def discard(value of Failures.Failure of ({fields})) ret Unit =\n  return ()\ndef main() ret Bool requires [FileRead, State] =\n  let stream be when call open stream(using: SourceAdapter {{items: [1,2]}})\n    is perfect with value then\n      yield value\n    is imperfect with _ then\n      return false\n  perform call discard(value: Failures.Failure {{{values}}})\n  return true\n"
        );
        let errors = fixture.compile(&source).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.code == "E_RESOURCE" && error.rule == Some("R052")),
            "{fields}: {errors:#?}"
        );
    }
}

fn task(body: &str) -> String {
    format!(
        "def main(using workers of TaskAuthority, state state of State) ret Bool requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n{}\n  return when call run tasks(in: [work], maximum: 1, using: workers)\n    is perfect with values then\n      yield true\n    is imperfect with issue then\n      yield false\n",
        body.lines()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

#[test]
fn failure_keeps_plain_task_data_transferable_and_task_local_cells_restricted() {
    let fixture = Fixture::new();
    fixture.compile(&task("let retained be Failures.Failure {reason: \"typed\", context: 42}\nlet work be function() ret Outcome of (Failures.Failure of (String, Int)) because String =\n  return perfect with retained")).unwrap();
    for body in [
        "let cell be call new cell(value: 42, using: state)\nlet retained be Failures.Failure {reason: \"typed\", context: cell}\nlet work be function() ret Outcome of Int because String requires [State] =\n  return perfect with call read cell(from: retained.context)",
        "let work be function() ret Outcome of (Failures.Failure of (String, Cell of (Int))) because String requires [State] =\n  let cell be call new cell(value: 42, using: state)\n  return perfect with Failures.Failure {reason: \"typed\", context: cell}",
    ] {
        let errors = fixture.compile(&task(body)).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|error| error.code == "E_RESOURCE" && error.rule == Some("R058")),
            "{errors:#?}"
        );
    }
}
