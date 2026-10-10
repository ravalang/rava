//! Nested patterns on both engines (Design 117, decision 3): options,
//! outcomes, variants, tuples and literals nest, guards read nested names,
//! and Design 117's decoding example needs no second `when`.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use strings::*;

const SHAPES: &str = "type Color is either
  Red
  or Green
  or Blue
type Shape is either
  Dot
  or Line with Color
  or Both with Pair of Color and Color
def describe(of shape of Option of Shape) ret String =
  return when shape
    is absent then
      yield \"nothing\"
    is present with Shape.Dot then
      yield \"dot\"
    is present with Shape.Line with Color.Red then
      yield \"red line\"
    is present with Shape.Line with _ then
      yield \"line\"
    is present with Shape.Both with (Color.Red, _) then
      yield \"red pair\"
    is present with Shape.Both with (left, right) where left is right then
      yield \"same pair\"
    is present with Shape.Both with _ then
      yield \"pair\"
def code(of result of Outcome of (Option of Int) because Color) ret Int =
  return when result
    is perfect with present with 0 then
      yield 0
    is perfect with present with n then
      yield n
    is perfect with absent then
      yield -1
    is imperfect with Color.Red then
      yield -2
    is imperfect with _ then
      yield -3
";

#[test]
fn nested_patterns_select_the_first_matching_arm_on_both_engines() {
    let fixture = Fixture::new();
    let cases = [
        ("absent", "call describe(of: absent) == \"nothing\""),
        ("dot", "call describe(of: present with Shape.Dot) == \"dot\""),
        (
            "red line",
            "call describe(of: present with Shape.Line with Color.Red) == \"red line\"",
        ),
        (
            "other line",
            "call describe(of: present with Shape.Line with Color.Blue) == \"line\"",
        ),
        (
            "red pair",
            "call describe(of: present with Shape.Both with (Color.Red, Color.Blue)) == \"red pair\"",
        ),
        (
            "guarded pair",
            "call describe(of: present with Shape.Both with (Color.Green, Color.Green)) == \"same pair\"",
        ),
        (
            "guard falls through",
            "call describe(of: present with Shape.Both with (Color.Green, Color.Blue)) == \"pair\"",
        ),
        ("literal in an option", "call code(of: perfect with present with 0) == 0"),
        ("name in an option", "call code(of: perfect with present with 9) == 9"),
        ("absent in an outcome", "call code(of: perfect with absent) == -1"),
        ("variant reason", "call code(of: imperfect with Color.Red) == -2"),
        ("other reason", "call code(of: imperfect with Color.Blue) == -3"),
    ]
    .map(|(label, expression)| (label.to_owned(), expression.to_owned()));
    checks(&fixture, SHAPES, &cases);
}

#[test]
fn the_design_example_reads_a_decoding_issue_without_a_second_when() {
    let fixture = Fixture::new();
    let text = "domain App
import Rava.Bytes as Bytes
def offset(of detail of Bytes.MalformedUtf8Chunk) ret Index =
  return call index(value: detail's at's value + detail's invalid)
def malformed at(of result of Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue) ret Int =
  return when result
    is perfect with _ then
      yield -1
    is imperfect with Bytes.Utf8ChunkIssue.MalformedUtf8 with detail then
      yield call as integer(value: call offset(of: detail)'s value)
def main() ret Int =
  let chunk be when call Bytes.bytes(from: [99, 97, 255, 102])
    is perfect with value then
      yield value
    is imperfect with _ then
      yield call encode utf8(from: \"\")
  return call malformed at(of: call Bytes.decode utf8 chunk(from: chunk, using: call Bytes.new utf8 decoder()))
";
    for result in fixture.both(text, Default::default(), &[]) {
        assert_eq!(result.unwrap(), "3\n");
    }
}
