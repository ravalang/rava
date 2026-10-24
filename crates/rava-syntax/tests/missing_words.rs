//! A word or comma missing from a real program is named by the message, on the line it is
//! missing from: the removal experiment of 24 October 2026 as regression cases.
use rava_source::{SourceLimit, SourceStore};

fn first_error(text: &str) -> (String, usize) {
    let source = SourceStore::default()
        .add("missing.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let diagnostics = rava_syntax::parse(&source).unwrap_err();
    let diagnostic = &diagnostics[0];
    let span = diagnostic
        .labels
        .iter()
        .find(|label| label.primary)
        .map(|label| label.span)
        .unwrap();
    let line = text[..span.range().start].matches('\n').count() + 1;
    (diagnostic.message.to_string(), line)
}

fn case(body: &str, expected: &str, line: usize) {
    let text = format!(
        "domain Missing\n\ntype AppIssue is either\n  Reading with String\n\ndef main(using grant of Int) ret Outcome of Int because AppIssue =\n{body}"
    );
    let (message, at) = first_error(&text);
    assert!(message.contains(expected), "{body:?}: {message}");
    assert_eq!(at, line, "{body:?}: {message}");
}

#[test]
fn a_missing_because_after_the_mark_is_named() {
    case(
        "  let value be (call f(x: 1))? Reading\n  return perfect with value\n",
        "joined by `because`",
        7,
    );
}

#[test]
fn a_missing_case_before_with_is_named() {
    case("  return with 1\n", "`with` follows a case", 7);
}

#[test]
fn a_missing_imperfect_with_is_named() {
    case(
        "  return imperfect AppIssue.Reading with \"x\"\n",
        "`imperfect` needs `with`",
        7,
    );
}

#[test]
fn a_missing_call_is_named() {
    case(
        "  let value be configure text(using: grant)\n  return perfect with 1\n",
        "without `call`",
        7,
    );
}

#[test]
fn a_missing_comma_is_named() {
    case(
        "  let value be call f(left: 1 right: 2)\n  return perfect with value\n",
        "comma is missing before `right:`",
        7,
    );
}

#[test]
fn a_missing_let_is_named() {
    case(
        "  value be 1\n  return perfect with value\n",
        "starts with `let`",
        7,
    );
}

#[test]
fn a_value_on_its_own_line_is_named() {
    case(
        "  call f(x: 1)\n  return perfect with 1\n",
        "needs `yield` or `return`",
        7,
    );
}

#[test]
fn an_arm_without_when_is_named() {
    case(
        "  is perfect with value then\n    return perfect with value\n",
        "has no `when` above it",
        7,
    );
}

#[test]
fn a_case_without_with_is_named() {
    let (message, line) = first_error(
        "domain Missing\n\ntype AppIssue is either\n  Reading String\n\ndef main() ret Int =\n  return 1\n",
    );
    assert!(message.contains("joined by `with`"), "{message}");
    assert_eq!(line, 4);
}

#[test]
fn a_header_without_equals_is_reported_on_the_header() {
    let (message, line) = first_error(
        "domain Missing\n\ndef main() ret Int\n  let value be 1\n  return value\n\ndef other() ret Int =\n  return 2\n",
    );
    assert!(message.contains("ends without the `=`"), "{message}");
    assert_eq!(line, 3);
}

#[test]
fn a_parameter_without_of_is_named() {
    let (message, line) =
        first_error("domain Missing\n\ndef main(notes FileRead) ret Int =\n  return 1\n");
    assert!(message.contains("`of` is missing"), "{message}");
    assert_eq!(line, 3);
}

#[test]
fn a_missing_requires_is_named() {
    let (message, line) =
        first_error("domain Missing\n\ndef main() ret Int [Network] =\n  return 1\n");
    assert!(message.contains("follows `requires`"), "{message}");
    assert_eq!(line, 3);
}
