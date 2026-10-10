//! `Rava.Bytes` on both engines (Design 72 tests 2, 7 and 11): counts,
//! selection, slicing with its failures, construction
//! from octet values, lists, concatenation and search, including a value
//! larger than the String ceiling.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use strings::*;

/// A program with both modules imported.
const HEAD: &str = "import Rava.String as Strings\nimport Rava.Bytes as Bytes\n";

fn utf8(text: &str) -> String {
    format!("call encode utf8(from: {})", literal(text))
}
fn octets(values: &[u32]) -> String {
    let values = values.iter().map(u32::to_string).collect::<Vec<_>>();
    format!("call octets(from: [{}])", values.join(", "))
}
fn bytes(operation: &str, arguments: &[(&str, &str)]) -> String {
    call(operation, arguments).replacen("call Strings.", "call Bytes.", 1)
}
fn byte_range(start: usize, until: usize) -> String {
    format!(
        "Bytes.ByteRange {{start: {}, until: {}}}",
        index(start),
        index(until)
    )
}

/// The Bytes import, which follows the String import `checks` writes, and
/// `octets(from:)`, which builds Bytes from values known to be in range.
const OCTETS: &str = "import Rava.Bytes as Bytes
def octets(from values of List of Nat) ret Bytes =
  return when call Bytes.bytes(from: values)
    is perfect with value then
      yield value
    is imperfect with _ then
      yield call encode utf8(from: \"\")
";

fn run(cases: Vec<(String, String)>) {
    checks(&Fixture::new(), OCTETS, &cases);
}

#[test]
fn counts_selection_and_slices_report_their_coordinates_on_both_engines() {
    let hello = utf8("héllo");
    let mut cases = vec![
        (
            "byte count".to_string(),
            equal(bytes("byte count", &[("of", &hello)]), "6".into()),
        ),
        (
            "byte count of empty".into(),
            equal(bytes("byte count", &[("of", &utf8(""))]), "0".into()),
        ),
    ];
    for (at, expected) in [
        (0, "present with 104"),
        (1, "present with 195"),
        (5, "present with 111"),
        (6, "absent"),
        (99, "absent"),
    ] {
        cases.push((
            format!("byte at {at}"),
            equal(
                bytes("byte at", &[("in", &hello), ("at", &index(at))]),
                expected.into(),
            ),
        ));
    }
    for (start, until, expected) in [
        (1, 3, format!("perfect with {}", octets(&[195, 169]))),
        (0, 6, format!("perfect with {hello}")),
        (6, 6, format!("perfect with {}", utf8(""))),
        (0, 0, format!("perfect with {}", utf8(""))),
        (
            3,
            2,
            format!(
                "imperfect with Bytes.ByteRangeIssue.ReversedRange with Bytes.ReversedByteRange {{start: {}, until: {}}}",
                index(3),
                index(2)
            ),
        ),
        // Reversed bounds are reported before bounds beyond the end.
        (
            9,
            7,
            format!(
                "imperfect with Bytes.ByteRangeIssue.ReversedRange with Bytes.ReversedByteRange {{start: {}, until: {}}}",
                index(9),
                index(7)
            ),
        ),
        (
            2,
            7,
            format!(
                "imperfect with Bytes.ByteRangeIssue.OutsideBytes with Bytes.OutsideByteRange {{start: {}, until: {}, length: 6}}",
                index(2),
                index(7)
            ),
        ),
    ] {
        cases.push((
            format!("slice bytes {start}..{until}"),
            equal(
                bytes(
                    "slice bytes",
                    &[("from", &hello), ("range", &byte_range(start, until))],
                ),
                expected,
            ),
        ));
    }
    run(cases);
}

#[test]
fn construction_lists_and_concatenation_round_trip_on_both_engines() {
    let mut cases = Vec::new();
    for (values, expected) in [
        ("[]", format!("perfect with {}", utf8(""))),
        ("[104, 105]", format!("perfect with {}", utf8("hi"))),
        ("[0, 255]", format!("perfect with {}", octets(&[0, 255]))),
        (
            "[1, 256, 300]",
            format!(
                "imperfect with Bytes.ByteValueIssue.OutOfRange with Bytes.InvalidByteValue {{at: {}, value: 256}}",
                index(1)
            ),
        ),
        (
            "[7, 1180591620717411303424]",
            format!(
                "imperfect with Bytes.ByteValueIssue.OutOfRange with Bytes.InvalidByteValue {{at: {}, value: 1180591620717411303424}}",
                index(1)
            ),
        ),
    ] {
        cases.push((
            format!("bytes from {values}"),
            equal(bytes("bytes", &[("from", values)]), expected),
        ));
    }
    for text in ["", "hi", "héllo\u{0}"] {
        let value = utf8(text);
        cases.push((
            format!("byte list round trip {text:?}"),
            equal(
                bytes("bytes", &[("from", &bytes("byte list", &[("of", &value)]))]),
                format!("perfect with {value}"),
            ),
        ));
    }
    cases.push((
        "byte list of empty".into(),
        equal(bytes("byte list", &[("of", &utf8(""))]), "[]".into()),
    ));
    for (left, right) in [("ab", "c"), ("", "c"), ("ab", ""), ("", "")] {
        cases.push((
            format!("concatenate bytes {left:?} {right:?}"),
            equal(
                bytes(
                    "concatenate bytes",
                    &[("left", &utf8(left)), ("right", &utf8(right))],
                ),
                utf8(&format!("{left}{right}")),
            ),
        ));
    }
    run(cases);
}

#[test]
fn octet_search_follows_the_matching_rule_on_both_engines() {
    let mut cases = Vec::new();
    let found = |start: usize, until: usize| {
        format!("perfect with present with {}", byte_range(start, until))
    };
    for (haystack, needle, start, expected) in [
        ("abc", "", 0, found(0, 0)),
        ("abc", "", 3, found(3, 3)),
        ("", "", 0, found(0, 0)),
        ("", "a", 0, "perfect with absent".to_string()),
        ("abc", "abc", 0, found(0, 3)),
        ("aaa", "aa", 0, found(0, 2)),
        ("aaa", "aa", 1, found(1, 3)),
        ("aaa", "aa", 2, "perfect with absent".to_string()),
        ("banana", "ana", 2, found(3, 6)),
        ("a\u{0}b\u{0}", "\u{0}", 2, found(3, 4)),
        // `©` ends with the same octet as `é` but starts differently.
        ("é", "\u{a9}", 0, "perfect with absent".to_string()),
    ] {
        cases.push((
            format!("find bytes {haystack:?} {needle:?} from {start}"),
            equal(
                bytes(
                    "find bytes",
                    &[
                        ("in", &utf8(haystack)),
                        ("matching", &utf8(needle)),
                        ("starting", &index(start)),
                    ],
                ),
                expected,
            ),
        ));
    }
    cases.push((
        "find bytes inside a scalar's encoding".into(),
        equal(
            bytes(
                "find bytes",
                &[
                    ("in", &utf8("é")),
                    ("matching", &octets(&[169])),
                    ("starting", &index(0)),
                ],
            ),
            found(1, 2),
        ),
    ));
    cases.push((
        "find bytes from beyond the end".into(),
        equal(
            bytes(
                "find bytes",
                &[("in", &utf8("abc")), ("matching", &utf8("a")), ("starting", &index(4))],
            ),
            format!(
                "imperfect with Bytes.ByteSearchIssue.SearchStartOutsideBytes with Bytes.OutsideByteSearch {{start: {}, length: 3}}",
                index(4)
            ),
        ),
    ));
    run(cases);
}

#[test]
fn bytes_beyond_the_string_ceiling_are_counted_sliced_and_searched_on_both_engines() {
    // Two copies of a 1 MiB String's encoding make 2 MiB of Bytes.
    let large = "call large bytes()";
    let definitions = OCTETS.to_string()
        + "def large bytes() ret Bytes =
  let half be call encode utf8(from: call Strings.repeat string(value: \"a\", times: 1048575))
  return call Bytes.concatenate bytes(left: call Bytes.concatenate bytes(left: half, right: call encode utf8(from: \"b\")), right: call Bytes.concatenate bytes(left: half, right: call encode utf8(from: \"c\")))
";
    let cases = vec![
        (
            "byte count of 2 MiB".to_string(),
            equal(bytes("byte count", &[("of", large)]), "2097152".into()),
        ),
        (
            "slice of 2 MiB".into(),
            equal(
                bytes(
                    "byte count",
                    &[(
                        "of",
                        &format!(
                            "call whole(of: {})",
                            bytes(
                                "slice bytes",
                                &[("from", large), ("range", &byte_range(0, 2_097_152))]
                            )
                        ),
                    )],
                ),
                "2097152".into(),
            ),
        ),
        (
            "find in 2 MiB".into(),
            equal(
                bytes(
                    "find bytes",
                    &[
                        ("in", large),
                        ("matching", &utf8("ac")),
                        ("starting", &index(0)),
                    ],
                ),
                format!(
                    "perfect with present with {}",
                    byte_range(2_097_150, 2_097_152)
                ),
            ),
        ),
    ];
    let definitions = definitions
        + "def whole(of sliced of Outcome of Bytes because Bytes.ByteRangeIssue) ret Bytes =
  return when sliced
    is perfect with value then
      yield value
    is imperfect with _ then
      yield call encode utf8(from: \"\")
";
    checks(&Fixture::new(), &definitions, &cases);
}

#[test]
fn byte_lists_and_storage_beyond_the_budgets_fault_before_construction_on_both_engines() {
    let fixture = Fixture::new();
    let program = |result: &str, expression: String| {
        format!("domain App\n{HEAD}def main() ret {result} =\n  return {expression}\n")
    };
    // A 1 MiB value's list would need 4,194,304 managed values.
    refused(
        fixture.both(
            &program(
                "Nat",
                format!(
                    "call size(of: {})",
                    bytes(
                        "byte list",
                        &[("of", "call encode utf8(from: call Strings.repeat string(value: \"a\", times: 1048576))")],
                    )
                ),
            ),
            Default::default(),
            &[],
        ),
        "live managed values",
    );
}
