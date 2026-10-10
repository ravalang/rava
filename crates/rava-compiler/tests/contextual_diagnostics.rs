use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
};
fn source(code: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("basic.rava", code.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn example(rhs: &str) -> String {
    format!(
        "def triple(value of Int) ret Int =\n  return value times 3\n\ndef multiply(value of Int, by factor of Int) ret Int =\n  return value times{rhs}\n\ndef main() ret Int =\n  return call multiply(value: 6, by: 7)\n"
    )
}
#[test]
fn complete_program_and_both_incomplete_forms_share_actual_parameter_knowledge() {
    assert!(rava_compiler::compile(&source(&example(" factor"))).is_ok());
    for rhs in ["", " facto", " facotr"] {
        let source = source(&example(rhs));
        let errors = rava_compiler::compile(&source).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        let error = &errors[0];
        assert!(error.message.contains("Did you mean `factor`"), "{error:?}");
        let e = error.explanation.as_ref().unwrap();
        assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Binding { name, value_type, label } if name == "factor" && value_type == "Int" && label.as_deref() == Some("by"))));
        assert!(e.proposals[0].preview.contains("return value times factor"));
        let at = error.labels[0].span;
        if rhs.is_empty() {
            assert!(at.range().is_empty());
            assert_eq!(
                &source.text()[at.range().start - 5..at.range().start],
                "times"
            );
            let output = rava_diagnostics::human(
                error,
                &rava_diagnostics::Sources::new([source.as_ref()]),
                false,
            );
            assert!(output.contains("return value times ⟨Int⟩"), "{output}");
            assert!(!output.contains('^'), "{output}");
        } else {
            assert_eq!(source.slice(at).unwrap(), rhs.trim());
        }
    }
}
#[test]
fn names_labels_and_other_functions_do_not_hardcode_the_hint() {
    let code = example("")
        .replace("factor", "scale")
        .replace("by ", "using ")
        .replace("by:", "using:");
    let errors = rava_compiler::compile(&source(&code)).unwrap_err();
    let e = errors[0].explanation.as_ref().unwrap();
    assert!(errors[0].message.contains("Did you mean `scale`"));
    assert!(e.proposals[0].message.contains("`using:`"));
    assert!(e.proposals.iter().all(|p| {
        !p.edits
            .iter()
            .any(|e| ["3", "7"].contains(&e.replacement.trim()))
    }));
}
#[test]
fn equal_candidates_are_alternatives_and_wrong_types_are_excluded() {
    let code = "def multiply(value of Int, scale of Int, factor of Int, text of String) ret Int =\n  return value times\n";
    let errors = rava_compiler::compile(&source(code)).unwrap_err();
    let e = errors[0].explanation.as_ref().unwrap();
    assert!(!errors[0].message.contains("Did you mean"));
    let edits: Vec<_> = e
        .proposals
        .iter()
        .map(|p| p.edits[0].replacement.trim())
        .collect();
    assert_eq!(&edits[..2], &["scale", "factor"]);
    assert!(!edits.contains(&"text"));
}
#[test]
fn an_unavailable_or_wrong_typed_typo_target_is_not_offered() {
    for code in [
        "def other(factor of Int) ret Int =\n  return factor\ndef main() ret Int =\n  return 6 times facto\n",
        "def multiply(value of Int, factor of String) ret Int =\n  return value times facto\n",
    ] {
        let errors = rava_compiler::compile(&source(code)).unwrap_err();
        assert!(errors[0].explanation.as_ref().unwrap().proposals.is_empty());
    }
}
#[test]
fn incomplete_operands_and_arguments_never_receive_a_complete_certificate() {
    for code in [example(""), "def f(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  return call f(value: )\n".into()] {
        let source = source(&code);
        let parsed = rava_syntax::parse_recovering(&source);
        assert!(parsed.complete().is_none());
        assert!(!parsed.module.functions.is_empty());
        assert!(rava_compiler::compile(&source).is_err());
    }
}
#[test]
fn recovered_ast_mutation_cannot_mutate_the_frozen_complete_module() {
    let source = source("def main() ret Int =\n  return 42\n");
    let mut parsed = rava_syntax::parse_recovering(&source);
    parsed.module.functions.clear();
    assert!(rava_compiler::compile_parsed(&source, parsed.complete().unwrap().clone()).is_ok());
    let other = self::source("def main() ret Int =\n  return 0\n");
    assert!(rava_compiler::compile_parsed(&other, parsed.complete().unwrap().clone()).is_err());
}
#[test]
fn independent_damaged_functions_are_analyzed_without_accepting_partial_code() {
    let code = "def first(value of Int, by factor of Int) ret Int =\n  return value times\ndef second(count of Int) ret Int =\n  return coutn\n";
    let report = rava_compiler::analyze(&source(code));
    assert_eq!(report.diagnostics.len(), 2, "{:?}", report.diagnostics);
    assert_eq!(
        report.diagnostics[0].explanation.as_ref().unwrap().reason,
        Reason::UnknownBinding
    );
    assert_eq!(
        report.diagnostics[1].explanation.as_ref().unwrap().reason,
        Reason::MissingExpression
    );
}

#[test]
fn type_differences_retain_return_and_label_type_origins() {
    for (code, headline) in [
        (
            "def main() ret Int =\n  return true\n",
            "`main` returns Int",
        ),
        (
            "def multiply(value of Int, by factor of Int) ret Int =\n  return value times factor\ndef main() ret Int =\n  return call multiply(value: 2, by: true)\n",
            "`by:` needs Int",
        ),
    ] {
        let source = source(code);
        let errors = rava_compiler::compile(&source).unwrap_err();
        let d = &errors[0];
        assert!(d.message.contains(headline), "{d:?}");
        assert!(
            d.labels
                .iter()
                .any(|l| !l.primary && source.slice(l.span).unwrap() == "Int"),
            "{d:?}"
        );
        let e = d.explanation.as_ref().unwrap();
        assert_eq!(e.reason, Reason::TypeMismatch);
        assert!(
            e.facts
                .iter()
                .any(|f| f.value == FactValue::ActualType("Bool".into()))
        );
        assert!(!e.causes.is_empty());
    }
}

#[test]
fn absent_branch_offers_a_checked_conditional_example_or_a_real_fallback() {
    use rava_source::diagnostic::{ProposalKind, ValidationResult, ValidationScope};
    for fallback in [false, true] {
        let argument = if fallback { ", fallback of Int" } else { "" };
        let code = format!(
            "def read(value of Option of Int{argument}) ret Int =\n  let number be when value\n    is present with item then\n      yield item\n  return number\n"
        );
        let source = source(&code);
        let errors = rava_compiler::compile(&source).unwrap_err();
        let d = &errors[0];
        assert_eq!(
            d.message.as_ref(),
            "What should `number` be when `value` is absent?"
        );
        assert!(d.notes[0].contains("Option of Int"));
        assert!(d.notes[0].contains("`item`"));
        let e = d.explanation.as_ref().unwrap();
        let p = &e.proposals[0];
        assert_eq!(
            p.kind,
            if fallback {
                ProposalKind::Hint
            } else {
                ProposalKind::Example
            }
        );
        assert_eq!(
            p.preview,
            if fallback {
                "is absent then\n  yield fallback"
            } else {
                "is absent then\n  yield 0"
            }
        );
        assert_eq!(
            p.validation,
            Some((ValidationScope::EnclosingBody, ValidationResult::Checked)),
            "{p:?}"
        );
        assert_eq!(p.assumption.is_some(), !fallback);
        assert!(
            e.proposals
                .iter()
                .all(|p| !p.preview.contains("yield item"))
        );
        let mut patched = code.clone();
        patched.replace_range(p.edits[0].span.range(), &p.edits[0].replacement);
        assert!(
            rava_compiler::compile(&self::source(&patched)).is_ok(),
            "{patched}"
        );
    }
}

#[test]
fn guarded_and_open_matches_explain_the_remaining_paths() {
    for code in [
        "def main(value of Option of Int) ret Int =\n  return when value\n    is present with item where item > 0 then\n      yield item\n    is absent then\n      yield 0\n",
        "def choose(value of Int) ret Int =\n  return when value\n    is 0 then\n      yield 0\n",
    ] {
        let errors = rava_compiler::compile(&source(code)).unwrap_err();
        let d = &errors[0];
        assert_eq!(d.explanation.as_ref().unwrap().reason, Reason::MissingCases);
        if code.contains("where") {
            assert!(d.labels.iter().any(|l| l.message.contains("guarded")));
        } else {
            assert!(d.notes[0].contains("otherwise"));
        }
    }
}

#[test]
fn a_moved_stream_is_removed_from_typo_suggestions() {
    let code = "def consume(stream of Stream of (Int, StreamIssue)) ret Unit requires [State, FileRead] =\n  return when call close stream(stream: stream)\n    is perfect with acknowledgement then\n      yield acknowledgement\n    is imperfect with reason then\n      yield ()\ndef twice(stream of Stream of (Int, StreamIssue)) ret Unit requires [State, FileRead] =\n  perform call consume(stream: stream)\n  return call consume(stream: strem)\n";
    let errors = rava_compiler::compile(&source(code)).unwrap_err();
    let d = errors.iter().find(|d| d.code == "E_SCOPE").unwrap();
    assert!(
        d.explanation.as_ref().unwrap().proposals.is_empty(),
        "{d:?}"
    );
    assert!(!d.message.contains("Did you mean"));
}
