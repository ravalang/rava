//! R020/R021 require explicit completion inside every match arm.
use rava_source::{SourceLimit, SourceStore};

fn compile(text: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let source = SourceStore::default()
        .add("completion.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}
#[test]
fn statement_match_arm_requires_explicit_completion() {
    let text = "def main() ret Int =\n  when true\n    is true then\n      let value be 1\n    is false then\n      yield ()\n  return 42\n";
    let errors = compile(text).unwrap_err();
    assert_eq!(errors[0].code, "E_MISSING_RETURN");
    assert!(
        compile(&text.replace(
            "      let value be 1\n",
            "      let value be 1\n      yield ()\n"
        ))
        .is_ok()
    );
}
#[test]
fn unit_operation_inside_an_arm_still_requires_its_yield() {
    let text = "def operation() ret Unit =\n  return ()\ndef main() ret Int =\n  when true\n    is anything then\n      perform call operation()\n  return 42\n";
    assert_eq!(compile(text).unwrap_err()[0].code, "E_MISSING_RETURN");
}
#[test]
fn surrounding_repeat_does_not_supply_a_missing_match_arm_exit() {
    let text = "def main() ret Int =\n  return repeat with state be 42\n    when true\n      is anything then\n        let value be state\n    finish with state\n";
    assert_eq!(compile(text).unwrap_err()[0].code, "E_MISSING_RETURN");
}
