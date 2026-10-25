//! `Rava.Text` on both engines (Design 72 test 9):
//! paragraph Strings agree with plain text for nested sections, spans, line
//! breaks and empty paragraphs; plain paragraphs round-trip; the language is
//! checked; and the Text bounds fault without partial output.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use strings::*;

/// The Text import, which follows the String import `checks` writes, and
/// helpers that build Texts and compare their two projections.
const DEFINITIONS: &str = "import Rava.Text as Texts
def document(of blocks of List of TextBlock) ret Text =
  return when call make text(content: blocks, language: \"en\", annotations: [], provenance: [])
    is perfect with value then
      yield value
    is imperfect with _ then
      yield call make plain text(from: \"invalid\")
def projections agree(for value of Text) ret Bool =
  return call plain text(from: value) == call Strings.join strings(in: call Texts.paragraph strings(of: value), separator: \"\\n\\n\")
def round trip(of items of List of String) ret Bool =
  return when call Texts.make paragraph text(from: items, language: \"und\")
    is perfect with value then
      yield call Texts.paragraph strings(of: value) == items
    is imperfect with _ then
      yield false
";

fn paragraph(inlines: &[&str]) -> String {
    format!("TextBlock.Paragraph with [{}]", inlines.join(", "))
}
fn literal_inline(text: &str) -> String {
    format!("TextInline.Literal with {}", literal(text))
}
fn section(blocks: &[String]) -> String {
    format!(
        "TextBlock.Section with call document(of: [{}])",
        blocks.join(", ")
    )
}
const BREAK: &str = "TextInline.LineBreak";

#[test]
fn paragraph_strings_agree_with_plain_text_on_both_engines() {
    let span = format!(
        "TextInline.Span with TextSpan {{children: [{}, {BREAK}], annotations: []}}",
        literal_inline("y")
    );
    let documents: Vec<(&str, Vec<String>, Vec<&str>)> = vec![
        (
            "two paragraphs",
            vec![
                paragraph(&[&literal_inline("one")]),
                paragraph(&[&literal_inline("two")]),
            ],
            vec!["one", "two"],
        ),
        (
            "a line break",
            vec![paragraph(&[
                &literal_inline("a"),
                BREAK,
                &literal_inline("b"),
            ])],
            vec!["a\nb"],
        ),
        (
            "a span",
            vec![paragraph(&[
                &literal_inline("x"),
                &span,
                &literal_inline("z"),
            ])],
            vec!["xy\nz"],
        ),
        (
            "an empty paragraph",
            vec![paragraph(&[]), paragraph(&[&literal_inline("after")])],
            vec!["", "after"],
        ),
        (
            "a section",
            vec![
                paragraph(&[&literal_inline("intro")]),
                section(&[
                    paragraph(&[&literal_inline("inner 1")]),
                    paragraph(&[&literal_inline("inner 2")]),
                ]),
                paragraph(&[&literal_inline("outro")]),
            ],
            vec!["intro", "inner 1", "inner 2", "outro"],
        ),
        (
            "an empty section",
            vec![section(&[]), paragraph(&[&literal_inline("only")])],
            vec!["only"],
        ),
        (
            "nested sections",
            vec![section(&[section(&[paragraph(&[&literal_inline(
                "deep",
            )])])])],
            vec!["deep"],
        ),
        (
            "a literal holding a paragraph separator",
            vec![
                paragraph(&[&literal_inline("a\n\nb")]),
                paragraph(&[&literal_inline("c")]),
            ],
            vec!["a\n\nb", "c"],
        ),
        ("no content", vec![], vec![]),
    ];
    let mut cases = Vec::new();
    for (name, blocks, expected) in documents {
        let value = format!("call document(of: [{}])", blocks.join(", "));
        cases.push((
            format!("paragraph strings of {name}"),
            equal(
                format!("call Texts.paragraph strings(of: {value})"),
                list(&expected),
            ),
        ));
        cases.push((
            format!("projections agree for {name}"),
            format!("call projections agree(for: {value})"),
        ));
    }
    for items in [
        "[\"a\", \"b\"]",
        "[\"a\", \"a\\n\\nb\", \"\", \"c\"]",
        "[]",
        "[\"\"]",
    ] {
        cases.push((
            format!("make paragraph text round trip {items}"),
            format!("call round trip(of: {items})"),
        ));
    }
    cases.push((
        "an invalid language".into(),
        equal(
            "call Texts.make paragraph text(from: [\"a\"], language: \"not a tag!\")".into(),
            "imperfect with TextIssue.InvalidLanguage".into(),
        ),
    ));
    for (name, expression) in [
        (
            "bulk join content",
            "call plain text(from: call Texts.join text(from: [text\"Olá, \", text\"Ana\", text\"!\"])) == \"Olá, Ana!\"",
        ),
        (
            "bulk join empty list",
            "call plain text(from: call Texts.join text(from: [])) == \"\"",
        ),
        (
            "bulk join empty language",
            "(call Texts.join text(from: [])).language == \"und\"",
        ),
        (
            "bulk join paragraph boundary",
            "call Texts.paragraph strings(of: call Texts.join text(from: [call document(of: [TextBlock.Paragraph with [TextInline.Literal with \"one\"], TextBlock.Paragraph with [TextInline.Literal with \"two\"]]), text\"three\"])) == [\"one\", \"twothree\"]",
        ),
        (
            "bulk join projection law",
            "call projections agree(for: call Texts.join text(from: [text\"ação\", text\" 🌱\"]))",
        ),
    ] {
        cases.push((name.into(), expression.into()));
    }
    checks(&Fixture::new(), DEFINITIONS, &cases);
}

#[test]
fn texts_beyond_the_node_bound_fault_without_partial_output_on_both_engines() {
    let fixture = Fixture::new();
    // Each level holds the previous Text twice as sections, so its logical
    // nodes double; fourteen levels pass 16,384 nodes without building a
    // long list.
    let program = format!(
        "domain App\nimport Rava.String as Strings\n{DEFINITIONS}def doubled(times of Int, text of Text) ret Text =
  return when times
    is 0 then
      yield text
    otherwise
      yield call doubled(times: times - 1, text: call document(of: [TextBlock.Section with text, TextBlock.Section with text]))
def main() ret Nat =
  return call size(of: call Texts.paragraph strings(of: call doubled(times: 14, text: call document(of: [TextBlock.Paragraph with [TextInline.Literal with \"p\"]]))))
"
    );
    refused(
        fixture.both(&program, Default::default(), &[]),
        "Text nodes",
    );
}
