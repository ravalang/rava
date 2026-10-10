//! `Rava.Bytes`'s UTF-8 decoding on both engines (Design 72 tests 7, 8 and
//! 11): chunks split inside scalars, malformed
//! subparts with their positions, hand-built decoders, the end of a stream,
//! lossy replacement and the String ceiling.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use strings::*;

/// The Bytes import, which follows the String import `checks` writes, and
/// helpers that build octets, decoders and expected results.
const DEFINITIONS: &str = "import Rava.Bytes as Bytes
def octets(from values of List of Nat) ret Bytes =
  return when call Bytes.bytes(from: values)
    is perfect with value then
      yield value
    is imperfect with _ then
      yield call encode utf8(from: \"\")
def decoder(holding values of List of Nat) ret Bytes.Utf8Decoder =
  return Bytes.Utf8Decoder { pending: call octets(from: values) }
def chunk(of values of List of Nat, after held of List of Nat) ret Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue =
  return call Bytes.decode utf8 chunk(from: call octets(from: values), using: call decoder(holding: held))
def decoded(text of String, pending values of List of Nat) ret Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue =
  return perfect with Bytes.DecodedChunk { decoded: text, decoder: call decoder(holding: values) }
def malformed(decoded text of String, at position of Nat, invalid count of Nat, pending held of Nat) ret Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue =
  return imperfect with Bytes.Utf8ChunkIssue.MalformedUtf8 with Bytes.MalformedUtf8Chunk { decoded: text, at: call index(value: position), invalid: count, pending: held }
def two chunks(first of List of Nat, second of List of Nat) ret String =
  return when call chunk(of: first, after: [])
    is perfect with one then
      yield when call Bytes.decode utf8 chunk(from: call octets(from: second), using: one's decoder)
        is perfect with two then
          yield when call Bytes.end utf8 decoding(using: two's decoder)
            is perfect with _ then
              yield call concatenate(left: one's decoded, right: two's decoded)
            is imperfect with _ then
              yield \"truncated\"
        is imperfect with _ then
          yield \"malformed\"
    is imperfect with _ then
      yield \"malformed\"
";

/// Octets, the malformed steps `(decoded, at, invalid)` resumption meets,
/// the text after the last step, and the lossy decoding of the whole.
type Resumption<'a> = (&'a [u32], &'a [(&'a str, usize, usize)], &'a str, &'a str);

fn decoded(text: &str, pending: &str) -> String {
    format!("call decoded(text: {}, pending: {pending})", literal(text))
}
fn malformed(text: &str, at: usize, invalid: usize, pending: usize) -> String {
    format!(
        "call malformed(decoded: {}, at: {at}, invalid: {invalid}, pending: {pending})",
        literal(text)
    )
}
fn chunk(values: &str, after: &str) -> String {
    format!("call chunk(of: {values}, after: {after})")
}

#[test]
fn chunks_report_malformed_subparts_at_their_exact_positions_on_both_engines() {
    let mut cases = vec![
        // A complete scalar, then an incomplete one that waits.
        (
            "complete and pending".to_string(),
            equal(chunk("[99, 97, 102, 195]", "[]"), decoded("caf", "[195]")),
        ),
        (
            "pending E2 with chunk 41".into(),
            equal(chunk("[65]", "[226]"), malformed("", 0, 0, 1)),
        ),
        (
            "pending E2 with chunk 82 41".into(),
            equal(chunk("[130, 65]", "[226]"), malformed("", 0, 1, 1)),
        ),
        (
            "pending F0 9F with chunk 41".into(),
            equal(chunk("[65]", "[240, 159]"), malformed("", 0, 0, 2)),
        ),
        (
            "a malformed sequence inside the chunk".into(),
            equal(chunk("[97, 98, 255, 99]", "[]"), malformed("ab", 2, 1, 0)),
        ),
        (
            "a malformed sequence after a completed scalar".into(),
            equal(
                chunk("[169, 120, 224, 128]", "[195]"),
                malformed("éx", 2, 1, 0),
            ),
        ),
        // Overlong forms, surrogate encodings and values above U+10FFFF.
        (
            "overlong".into(),
            equal(chunk("[192, 175]", "[]"), malformed("", 0, 1, 0)),
        ),
        (
            "surrogate".into(),
            equal(chunk("[237, 160, 128]", "[]"), malformed("", 0, 1, 0)),
        ),
        (
            "above U+10FFFF".into(),
            equal(chunk("[244, 144, 128, 128]", "[]"), malformed("", 0, 1, 0)),
        ),
        // Hand-built decoders are checked before anything else.
        (
            "pending continuation byte".into(),
            equal(chunk("[65]", "[128]"), malformed("", 0, 0, 1)),
        ),
        (
            "pending complete scalar".into(),
            equal(chunk("[65]", "[65]"), malformed("", 0, 0, 1)),
        ),
        (
            "four pending bytes".into(),
            equal(chunk("[]", "[226, 130, 172, 65]"), malformed("", 0, 0, 4)),
        ),
        // A valid decoder and an empty chunk give an equal decoder.
        (
            "empty chunk after a pending prefix".into(),
            equal(chunk("[]", "[226, 130]"), decoded("", "[226, 130]")),
        ),
        (
            "empty chunk and decoder".into(),
            equal(chunk("[]", "[]"), decoded("", "[]")),
        ),
    ];
    // A four-byte scalar split at each of its internal boundaries.
    for split in 1..4 {
        let scalar = ["240", "159", "152", "128"];
        cases.push((
            format!("😀 split after {split} bytes"),
            equal(
                format!(
                    "call two chunks(first: [{}], second: [{}])",
                    scalar[..split].join(", "),
                    scalar[split..].join(", ")
                ),
                literal("😀"),
            ),
        ));
    }
    // The end of the stream with 0 to 3 pending bytes.
    for pending in ["[]", "[226]", "[226, 130]", "[240, 159, 152]"] {
        let count = pending.matches(',').count() + usize::from(pending != "[]");
        cases.push((
            format!("end utf8 decoding with {count} pending"),
            equal(
                format!("call Bytes.end utf8 decoding(using: call decoder(holding: {pending}))"),
                if count == 0 {
                    "perfect with ()".into()
                } else {
                    format!(
                        "imperfect with Bytes.Utf8EndIssue.Truncated with Bytes.TruncatedUtf8 {{pending: {count}}}"
                    )
                },
            ),
        ));
    }
    checks(&Fixture::new(), DEFINITIONS, &cases);
}

#[test]
fn lossy_decoding_and_resumption_agree_with_strict_decoding_on_both_engines() {
    let mut cases = Vec::new();
    for (values, lossy) in [
        ("[97, 98, 255, 99, 100]", "ab\u{fffd}cd"),
        ("[192, 175]", "\u{fffd}\u{fffd}"),
        ("[237, 160, 128]", "\u{fffd}\u{fffd}\u{fffd}"),
        ("[244, 144, 128, 128]", "\u{fffd}\u{fffd}\u{fffd}\u{fffd}"),
        ("[226, 130, 65]", "\u{fffd}A"),
        ("[240, 159, 152]", "\u{fffd}"),
        ("[]", ""),
    ] {
        cases.push((
            format!("decode utf8 lossy {values}"),
            equal(
                format!("call Bytes.decode utf8 lossy(from: call octets(from: {values}))"),
                literal(lossy),
            ),
        ));
    }
    // Resuming with a new decoder at `at + invalid` after each malformed
    // subpart reproduces the lossy text without its replacements.
    let resumptions: [Resumption; 5] = [
        (
            &[97, 98, 255, 99, 100],
            &[("ab", 2, 1)],
            "cd",
            "ab\u{fffd}cd",
        ),
        (
            &[192, 175],
            &[("", 0, 1), ("", 0, 1)],
            "",
            "\u{fffd}\u{fffd}",
        ),
        (
            &[237, 160, 128],
            &[("", 0, 1); 3],
            "",
            "\u{fffd}\u{fffd}\u{fffd}",
        ),
        (
            &[244, 144, 128, 128],
            &[("", 0, 1); 4],
            "",
            "\u{fffd}\u{fffd}\u{fffd}\u{fffd}",
        ),
        (&[226, 130, 65], &[("", 0, 2)], "A", "\u{fffd}A"),
    ];
    for (values, steps, last, lossy) in resumptions {
        let list = |from: usize| {
            let rest = values[from..]
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>();
            format!("[{}]", rest.join(", "))
        };
        let (mut offset, mut text) = (0, String::new());
        for (decoded, at, invalid) in steps {
            cases.push((
                format!("resumption of {values:?} from {offset}"),
                equal(
                    chunk(&list(offset), "[]"),
                    malformed(decoded, *at, *invalid, 0),
                ),
            ));
            text.push_str(decoded);
            offset += at + invalid;
        }
        cases.push((
            format!("resumption of {values:?} ends from {offset}"),
            equal(chunk(&list(offset), "[]"), decoded(last, "[]")),
        ));
        text.push_str(last);
        assert_eq!(text, lossy.replace('\u{fffd}', ""));
    }
    // Chunk texts concatenate to the strict decoding of the whole.
    let text = "héllo 😀 wörld";
    let octets = text.bytes().map(|b| b.to_string()).collect::<Vec<_>>();
    for split in [1, 2, 7, 8, 9, 10, 11, 14] {
        cases.push((
            format!("two chunks split at {split}"),
            equal(
                format!(
                    "call two chunks(first: [{}], second: [{}])",
                    octets[..split].join(", "),
                    octets[split..].join(", ")
                ),
                literal(text),
            ),
        ));
    }
    cases.push((
        "strict decoding agrees".into(),
        equal(
            format!(
                "call decode utf8(from: call octets(from: [{}]))",
                octets.join(", ")
            ),
            format!("perfect with {}", literal(text)),
        ),
    ));
    checks(&Fixture::new(), DEFINITIONS, &cases);
}

#[test]
fn decoding_sizes_are_checked_against_the_string_ceiling_on_both_engines() {
    let fixture = Fixture::new();
    let program = |result: &str, body: &str| {
        format!(
            "domain App\nimport Rava.String as Strings\n{DEFINITIONS}def letters(count of Nat) ret Bytes =\n  return call encode utf8(from: call Strings.repeat string(value: \"a\", times: count))\ndef main() ret {result} =\n{body}"
        )
    };
    // A 1,048,577-byte chunk, and a 1,048,576-byte chunk after one pending
    // byte, fault before decoding.
    for (chunk, pending) in [
        (
            "call Bytes.concatenate bytes(left: call letters(count: 1048576), right: call octets(from: [97]))",
            "[]",
        ),
        ("call letters(count: 1048576)", "[226]"),
    ] {
        refused(
            fixture.both(
                &program(
                    "Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue",
                    &format!(
                        "  return call Bytes.decode utf8 chunk(from: {chunk}, using: call decoder(holding: {pending}))\n"
                    ),
                ),
                Default::default(),
                &[],
            ),
            "String bytes",
        );
    }
    // A 2 MiB value faults in lossy decoding before any pass.
    refused(
        fixture.both(
            &program(
                "String",
                "  return call Bytes.decode utf8 lossy(from: call Bytes.concatenate bytes(left: call letters(count: 1048576), right: call letters(count: 1048576)))\n",
            ),
            Default::default(),
            &[],
        ),
        "String bytes",
    );
    // At the ceiling: 1,048,576 bytes with an empty decoder and lossily, and
    // 1,048,573 bytes after three pending bytes, decode; a 2 MiB pending
    // value is malformed rather than a fault.
    let sizes = program(
        "List of Nat",
        "  let exact be call letters(count: 1048576)
  let completed be call Bytes.concatenate bytes(left: call octets(from: [128]), right: call letters(count: 1048572))
  return [call decoded size(of: call Bytes.decode utf8 chunk(from: exact, using: call Bytes.new utf8 decoder())), call Strings.utf8 byte count(of: call Bytes.decode utf8 lossy(from: exact)), call decoded size(of: call Bytes.decode utf8 chunk(from: completed, using: call decoder(holding: [240, 159, 152]))), call pending size(of: call Bytes.decode utf8 chunk(from: call encode utf8(from: \"\"), using: Bytes.Utf8Decoder { pending: call Bytes.concatenate bytes(left: exact, right: exact) }))]
def decoded size(of result of Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue) ret Nat =
  return when result
    is perfect with piece then
      yield call Strings.utf8 byte count(of: piece's decoded)
    is imperfect with _ then
      yield 0
def pending size(of result of Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue) ret Nat =
  return when result
    is perfect with _ then
      yield 0
    is imperfect with issue then
      yield when issue
        is Bytes.Utf8ChunkIssue.MalformedUtf8 with detail then
          yield detail's pending
",
    );
    for result in fixture.both(&sizes, Default::default(), &[]) {
        assert_eq!(result.unwrap(), "[1048576, 1048576, 1048576, 2097152]\n");
    }
}
