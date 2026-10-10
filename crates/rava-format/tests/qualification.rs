//! Exact codec and boundary checks derived from the JSON profile.
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_format::{
    ErrorKind, MAX_DEPTH, MAX_INPUT, MAX_NODES, MAX_OUTPUT, Value, parse, parse_bytes, render,
};

#[test]
fn scalar_text_roundtrips_and_preserves_template_looking_content() {
    let mut samples = (0..=127)
        .filter_map(char::from_u32)
        .map(|c| c.to_string())
        .collect::<Vec<_>>();
    for scalar in [
        0x80, 0x7ff, 0x800, 0xd7ff, 0xe000, 0xfffe, 0xffff, 0x10000, 0x10ffff,
    ] {
        samples.push(char::from_u32(scalar).unwrap().to_string());
    }
    samples.extend([
        "${missing} $$".into(),
        "quote \" slash \\".into(),
        "e\u{301} é".into(),
    ]);
    for sample in samples {
        let value = Value::String(sample);
        for canonical in [false, true] {
            let encoded = render(&value, canonical).unwrap();
            assert_eq!(parse(&encoded, false).unwrap(), value);
        }
    }
    assert_eq!(
        parse(r#""\u0024{name}""#, true).unwrap(),
        Value::String("${name}".into())
    );
}

#[test]
fn exact_number_matrix_and_minimal_decimal_spelling() {
    for integer in -64..=64 {
        for scale in 0..=9 {
            let source = format!("{integer}e-{scale}");
            let expected = Value::Number(BigRational::new(
                BigInt::from(integer),
                BigInt::from(10).pow(scale),
            ));
            let parsed = parse(&source, false).unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(
                parse(&render(&parsed, true).unwrap(), false).unwrap(),
                expected
            );
        }
    }
    for (source, expected) in [
        ("-0.000e123", "0"),
        ("1.2300e-2", "0.0123"),
        ("100.0000", "100"),
        ("1e6", "1000000"),
        ("1e-6", "0.000001"),
    ] {
        assert_eq!(
            render(&parse(source, false).unwrap(), true).unwrap(),
            expected
        );
    }
}

#[test]
fn decoded_keys_and_scalar_order_are_consistent() {
    for source in [r#"{"a":1,"\u0061":2}"#, r#"{"😀":1,"\ud83d\ude00":2}"#] {
        assert_eq!(
            parse(source, false).unwrap_err().kind,
            ErrorKind::DuplicateKey
        );
    }
    let source = "{\"𐀀\":1,\"\u{e000}\":2,\"a\":3}";
    assert_eq!(
        render(&parse(source, false).unwrap(), true).unwrap(),
        "{\"a\":3,\"\u{e000}\":2,\"𐀀\":1}"
    );
    assert!(parse("{\"é\":1,\"e\u{301}\":2}", false).is_ok());
}

#[test]
fn every_single_byte_and_truncated_sequence_has_a_bounded_result() {
    for byte in 0u8..=255 {
        let input = [b'"', byte, b'"'];
        let result = parse_bytes(&input, false);
        assert_eq!(
            result.is_ok(),
            (32..=127).contains(&byte) && byte != b'"' && byte != b'\\',
            "byte={byte}"
        );
    }
    for input in [
        &[0xc0, 0xaf][..],
        &[0xe0, 0x80, 0x80],
        &[0xed, 0xa0, 0x80],
        &[0xf4, 0x90, 0x80, 0x80],
        &[0xe2],
        &[0xe2, 0x82],
    ] {
        assert_eq!(
            parse_bytes(input, false).unwrap_err().kind,
            ErrorKind::Syntax
        );
    }
    for input in ["[true,💡]", "{\"x\":é}", "1é", "\"\\u12é\""] {
        let error = parse(input, false).unwrap_err();
        assert!(input.get(error.range).is_some(), "{input}");
    }
}

#[test]
fn nesting_nodes_input_and_rendering_check_exact_boundaries() {
    let accepted = format!("{}0{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    assert!(parse(&accepted, false).is_ok());
    let rejected = format!("[{accepted}]");
    assert_eq!(parse(&rejected, false).unwrap_err().kind, ErrorKind::Limit);
    let accepted = Value::Array(vec![Value::Null; MAX_NODES - 1]);
    assert!(render(&accepted, false).is_ok());
    let rejected = Value::Array(vec![Value::Null; MAX_NODES]);
    assert_eq!(render(&rejected, false).unwrap_err().kind, ErrorKind::Limit);
    assert_eq!(
        parse(&" ".repeat(MAX_INPUT + 1), false).unwrap_err().kind,
        ErrorKind::Limit
    );
    let accepted = Value::String("x".repeat(MAX_OUTPUT - 2));
    assert_eq!(render(&accepted, false).unwrap().len(), MAX_OUTPUT);
    assert_eq!(
        render(&Value::String("x".repeat(MAX_OUTPUT - 1)), false)
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
    assert_eq!(
        render(&Value::String("\0".repeat(MAX_OUTPUT / 6 + 1)), false)
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
}

#[test]
fn numeric_expansion_and_nodes_obey_callers_scratch_budget() {
    assert!(rava_format::parse_bounded("null", false, 256).is_ok());
    assert_eq!(
        rava_format::parse_bounded("null", false, 255)
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
    assert_eq!(
        rava_format::parse_bounded("1e4096", false, 4096)
            .unwrap_err()
            .kind,
        ErrorKind::Limit
    );
    assert!(rava_format::parse_bounded("1e4096", false, 100_000).is_ok());
}

#[test]
fn extreme_exponents_render_within_parser_profile() {
    for source in ["1e4096", "-1e4096", "1e-4096", "-1.1e-4095"] {
        let value = parse(source, false).unwrap();
        for canonical in [false, true] {
            let encoded = render(&value, canonical).unwrap();
            assert_eq!(parse(&encoded, false).unwrap(), value, "{encoded}");
            assert_eq!(rava_format::rendered_len(&value).unwrap(), encoded.len());
        }
    }
}

#[test]
fn mantissa_and_exponent_combined_boundaries_roundtrip() {
    for source in [
        format!("0.{}1e-4096", "0".repeat(4085)),
        format!("{}1e4096", "1".repeat(4085)),
    ] {
        let value = parse(&source, false).unwrap();
        let encoded = render(&value, true).unwrap();
        assert_eq!(parse(&encoded, false).unwrap(), value);
    }
}

#[test]
fn malformed_raw_rationals_fail_without_factorization_loops() {
    for denominator in [0, -1] {
        let value = BigRational::new_raw(1.into(), denominator.into());
        assert_eq!(
            rava_format::number(&value).unwrap_err().kind,
            ErrorKind::UnsupportedValue
        );
    }
    assert_eq!(
        rava_format::number(&BigRational::new_raw(3.into(), 6.into())).unwrap(),
        "0.5"
    );
}
