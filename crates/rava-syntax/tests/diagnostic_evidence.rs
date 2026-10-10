use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::{path::Path, sync::Arc};

fn problem(text: &str) -> (Arc<SourceSnapshot>, Diagnostic) {
    let source = SourceStore::default()
        .add("syntax.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let mut diagnostics = rava_syntax::parse(&source).unwrap_err();
    for d in &diagnostics {
        d.explanation
            .as_ref()
            .expect("every syntax failure retains evidence")
            .validate()
            .unwrap();
    }
    (source, diagnostics.remove(0))
}

#[test]
fn lexical_families_retain_alternatives_and_original_ranges() {
    for (source, reason) in [
        ("\"unfinished", Reason::SourceString),
        ("\"one\ntwo", Reason::SourceString),
        ("\"\\q\"", Reason::SourceEscape),
        ("\"\\u1234\"", Reason::SourceEscape),
        ("\"\\u{}\"", Reason::SourceEscape),
        ("\"\\u{d800}\"", Reason::SourceEscape),
        ("\t", Reason::SourceTab),
        ("12foo", Reason::SourceNumber),
        ("1..2", Reason::SourceNumber),
        ("json\"\"\"{}", Reason::SourceNativeLiteral),
        ("`unfinished", Reason::SourcePhrase),
        ("`Bad phrase`", Reason::SourcePhrase),
        ("@", Reason::SourceCharacter),
    ] {
        let (source, d) = problem(source);
        let explanation = d.explanation.as_ref().unwrap();
        assert_eq!(explanation.reason, reason, "{d:?}");
        assert!(explanation.facts.iter().any(
            |f| matches!(&f.value, FactValue::Syntax { expected, .. } if !expected.is_empty())
        ));
        for label in d.labels {
            source.slice(label.span).unwrap();
        }
        assert!(!d.notes.is_empty());
    }
}

#[test]
fn delimiter_keeps_matching_opener_and_insertion_separate() {
    let (source, d) = problem("# é😀\r\ndef main() ret Int =\r\n  return (1]");
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "]");
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "(");
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Syntax { expected, found } if expected == &[String::from(")")] && found == "]")));
    let (source, d) = problem("def main() ret Int =\n  return (42");
    assert_eq!(
        d.labels[0].span.range(),
        source.text().len()..source.text().len()
    );
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::Insertion { expected: Some(s) } if s == ")"))
    );
    let (_, d) = problem(")");
    assert!(d.message.contains("no open expression"));
}

#[test]
fn indentation_reports_available_columns_and_origins() {
    let (source, d) = problem("def main() ret Int =\n    let value be 1\n  return value\n");
    assert_eq!(
        d.explanation.as_ref().unwrap().reason,
        Reason::SourceIndentation
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "  ");
    assert!(d.notes[0].contains("0 spaces, 4 spaces"));
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && l.message.contains("4 spaces"))
    );
}

#[test]
fn consumed_tokens_point_at_the_fault_and_expected_tokens_at_the_gap() {
    let (source, d) = problem("def add(42 of Int) ret Int =\n  return 0\n");
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "42");
    let (source, d) = problem("def main() ret Int =\n  let value 42\n  return 0\n");
    let at = source.text().find("42").unwrap();
    assert_eq!(d.labels[0].span.range(), at..at);
    assert!(
        d.explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::Insertion { expected: Some(s) } if s == "be"))
    );
}

#[test]
fn source_budgets_report_measured_values() {
    let (_, d) = problem(&format!("{}1{}", "(".repeat(400), ")".repeat(400)));
    assert_eq!(d.code, "E_LIMIT");
    assert_eq!(d.explanation.as_ref().unwrap().reason, Reason::SourceLimit);
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(f.value, FactValue::Budget { maximum: Some(m), observed: Some(n), .. } if n > m)));
}

#[test]
fn canonical_syntax_negatives_all_have_valid_evidence() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/spec/v0.1/conformance/syntax-negative");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        problem(&std::fs::read_to_string(path).unwrap());
    }
}

#[test]
fn consumed_headers_and_literal_paths_keep_the_faulting_token() {
    let (source, d) = problem("domain First\ndomain Second\ndef main() ret Int =\n  return 0\n");
    assert_eq!(
        source
            .position(d.labels[0].span.range().start)
            .unwrap()
            .line,
        2
    );
    assert_eq!(
        source
            .position(d.labels[1].span.range().start)
            .unwrap()
            .line,
        1
    );
    let source = SourceStore::default()
        .add(
            "module.rava",
            source.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    assert_eq!(
        rava_syntax::parse_recovering(&source)
            .module
            .domain
            .as_deref(),
        Some("First")
    );
    let (source, d) = problem("def main() ret Int =\n  return extract path 42 from value\n");
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "42");
    assert!(d.notes[0].contains("double quotes"));
}
