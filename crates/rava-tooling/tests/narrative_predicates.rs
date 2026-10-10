use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use rava_tooling::{FormatOptions, format};
use std::sync::Arc;

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add("predicates.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}

#[test]
fn narrative_spelling_survives_formatting_and_rechecks() {
    let text = "let equal be 7\nrule accepted for Int =\n  it>0 and is equal to (3+4) and is not equal to 8\nrule original for Int =\n  it is equal\ndef main() ret Bool =\n  return 7 satisfies accepted and 7 satisfies original\n";
    let before = source(text);
    rava_compiler::compile(&before).unwrap();
    let first = format(&before, FormatOptions::canonical()).unwrap();
    assert!(
        first
            .text
            .contains("it > 0 and is equal to (3 + 4) and is not equal to 8")
    );
    assert!(first.text.contains("it is equal\n"));
    let after = source(&first.text);
    rava_compiler::compile(&after).unwrap();
    let second = format(&after, FormatOptions::canonical()).unwrap();
    assert_eq!(first.text, second.text);
    assert!(!second.changed);
}

#[test]
fn aliases_and_continuations_keep_equality_type_restrictions() {
    let named = "rule named for String =\n  it is not \"\" and is equal to \"Ana\"\ndef main() ret Bool =\n  return \"Ana\" satisfies named\n";
    rava_compiler::compile(&source(named)).unwrap();
    for expression in ["1 is equal to true", "1 is not equal to true"] {
        let text = format!("def main() ret Bool =\n  return {expression}\n");
        assert!(rava_compiler::compile(&source(&text)).is_err());
    }
    let text = "rule valid for Int =\n  it > 0 and is equal to true\ndef main() ret Bool =\n  return 7 satisfies valid\n";
    assert!(rava_compiler::compile(&source(text)).is_err());
    let text = "let is be 1\nrule valid for Int =\n  it > 0 and is - 1 == 0\ndef main() ret Bool =\n  return 7 satisfies valid\n";
    rava_compiler::compile(&source(text)).unwrap();
}

#[test]
fn signed_alias_operands_format_as_unary_values() {
    let input = source(
        "rule negative for Int =\n  it<0 and is equal to - 1 and is not equal to + 1\ndef main() ret Bool =\n  return -1 satisfies negative\n",
    );
    let first = format(&input, FormatOptions::canonical()).unwrap();
    assert!(first.text.contains("is equal to -1 and is not equal to +1"));
    let second = format(&source(&first.text), FormatOptions::canonical()).unwrap();
    assert_eq!(first.text, second.text);
    rava_compiler::compile(&source(&first.text)).unwrap();
}

#[test]
fn each_continuation_operand_lowers_to_one_guarded_call() {
    let input = source(
        "def threshold() ret Int =\n  return 7\nrule accepted for Int =\n  it > 0 and is equal to call threshold() and is not equal to call threshold()\ndef main() ret Bool =\n  return 7 satisfies accepted\n",
    );
    let program = rava_compiler::compile(&input).unwrap();
    let mut calls = 0;
    for function in program.functions() {
        for (index, block) in function.blocks.iter().enumerate() {
            for instruction in &block.instructions {
                if let rava_core::Operation::Call {
                    function: target, ..
                } = instruction.operation
                    && program.functions()[target.0].name == "threshold"
                {
                    calls += 1;
                    assert!(index > 0, "the call must follow its conjunction guard");
                    assert!(function.blocks.iter().any(|predecessor| matches!(
                        predecessor.terminator,
                        rava_core::Terminator::Branch { yes, .. } if yes.0 == index
                    )));
                }
            }
        }
    }
    assert_eq!(calls, 2);
}
