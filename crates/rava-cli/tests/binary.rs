//! Binary representations exercised through both execution engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;

#[test]
fn binary_representations_preserve_values_bits_and_precise_failures() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-binary.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}

#[test]
fn encoding_expansion_is_checked_at_the_exact_output_limit() {
    let fixture = strings::Fixture::new();
    for (expression, length) in [
        (
            "call Binary.encode hex(from: call encode utf8(from: \"ab\"), lettercase: Binary.HexCase.Lower)",
            4,
        ),
        (
            "call Binary.encode base64(from: call encode utf8(from: \"a\"), alphabet: Binary.Base64Alphabet.Standard, padding: Binary.Base64Padding.Padded)",
            4,
        ),
        (
            "call Binary.encode base64(from: call encode utf8(from: \"a\"), alphabet: Binary.Base64Alphabet.Standard, padding: Binary.Base64Padding.Unpadded)",
            2,
        ),
        (
            "call Binary.encode base64(from: call encode utf8(from: \"ab\"), alphabet: Binary.Base64Alphabet.UrlSafe, padding: Binary.Base64Padding.Unpadded)",
            3,
        ),
        (
            "call Binary.encode base64(from: call encode utf8(from: \"ab\"), alphabet: Binary.Base64Alphabet.Standard, padding: Binary.Base64Padding.Padded)",
            4,
        ),
        (
            "call Binary.encode base64(from: call encode utf8(from: \"abc\"), alphabet: Binary.Base64Alphabet.Standard, padding: Binary.Base64Padding.Padded)",
            4,
        ),
        (
            "call Binary.encode base64(from: call encode utf8(from: \"abc\"), alphabet: Binary.Base64Alphabet.Standard, padding: Binary.Base64Padding.Unpadded)",
            4,
        ),
    ] {
        let source = format!(
            "import Rava.Binary as Binary\ndef main() ret String =\n  return {expression}\n"
        );
        for limit in [length - 1, length] {
            let mut config = rava_reference::Config::default();
            config.budgets.string_bytes = limit;
            for result in fixture.both(
                &source,
                config,
                &[("RAVA_MAX_STRING_BYTES", &limit.to_string())],
            ) {
                if limit == length {
                    assert_eq!(result.unwrap().trim_end().len(), length);
                } else {
                    assert!(result.unwrap_err().contains("String bytes"));
                }
            }
        }
    }
}

#[test]
fn decoding_numeric_limits_follow_the_value_and_float_storage() {
    let fixture = strings::Fixture::new();
    for (hex, signed, limit, passes) in [
        ("ffffffffffffffffffffffffffffffff", "Signed", 1, true),
        ("ffffffffffffffffffffffffffffffff", "Unsigned", 127, false),
        ("ffffffffffffffffffffffffffffffff", "Unsigned", 128, true),
        ("80000000000000000000000000000000", "Signed", 127, false),
        ("80000000000000000000000000000000", "Signed", 128, true),
    ] {
        let source = format!(
            "import Rava.Binary as Binary\ndef main() ret Outcome of Int because Binary.BinarySizeIssue =\n  let bytes be when call Binary.decode hex(from: \"{hex}\")\n    is perfect with value then\n      yield value\n    is imperfect with reason then\n      yield call encode utf8(from: \"\")\n  return call Binary.read integer(from: bytes, width: Binary.IntegerWidth.Bits128, signedness: Binary.Signedness.{signed}, order: Binary.ByteOrder.BigEndian)\n"
        );
        let mut config = rava_reference::Config::default();
        config.runtime.bits = limit;
        for result in fixture.both(&source, config, &[("RAVA_MAX_BITS", &limit.to_string())]) {
            if passes {
                assert!(result.unwrap().starts_with("perfect"));
            } else {
                assert!(result.unwrap_err().contains("integer bit length"));
            }
        }
    }
}

#[test]
fn float_bit_storage_keeps_its_existing_numeric_limit() {
    let fixture = strings::Fixture::new();
    let source = "import Rava.Binary as Binary\ndef main() ret Bool =\n  let bytes be when call Binary.decode hex(from: \"8000000000000000\")\n    is perfect with value then\n      yield value\n    is imperfect with reason then\n      yield call encode utf8(from: \"\")\n  return when call Binary.read float(from: bytes, order: Binary.ByteOrder.BigEndian)\n    is perfect with value then\n      yield (call Binary.encode hex(from: call Binary.write float(value: value, order: Binary.ByteOrder.BigEndian), lettercase: Binary.HexCase.Lower)) == \"8000000000000000\"\n    is imperfect with reason then\n      yield false\n";
    for limit in [63, 64] {
        let mut config = rava_reference::Config::default();
        config.runtime.bits = limit;
        for result in fixture.both(source, config, &[("RAVA_MAX_BITS", &limit.to_string())]) {
            if limit == 64 {
                assert_eq!(result.unwrap(), "true\n");
            } else {
                assert!(result.unwrap_err().contains("integer bit length"));
            }
        }
    }
}

#[test]
fn oversized_wrong_width_refuses_without_copying_the_input() {
    let fixture = strings::Fixture::new();
    let source = "import Rava.Binary as Binary\nimport Rava.Bytes as Bytes\nimport Rava.String as Strings\ndef main() ret Bool =\n  let text be call Strings.repeat string(value: \"x\", times: 1048576)\n  let bytes be call encode utf8(from: text)\n  let large be call Bytes.concatenate bytes(left: bytes, right: bytes)\n  return (call Binary.read integer(from: large, width: Binary.IntegerWidth.Bits8, signedness: Binary.Signedness.Unsigned, order: Binary.ByteOrder.BigEndian)) == (imperfect with Binary.BinarySizeIssue.WrongSize with Binary.BinarySize {expected: 1, actual: 2097152})\n";
    let config = rava_reference::Config {
        heap_bytes: 9 * 1024 * 1024,
        ..Default::default()
    };
    for result in fixture.both(source, config, &[("RAVA_MAX_HEAP_BYTES", "9437184")]) {
        assert_eq!(result.unwrap(), "true\n");
    }
}
