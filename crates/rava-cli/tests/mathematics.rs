//! Public numeric composition on the shared runtime through both engines.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;

#[test]
fn all_numeric_operations_compose_on_reference_and_native() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-mathematics.json"
    ))
    .unwrap();
    for result in fixture.both(case["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), case["output"].as_str().unwrap());
    }
}

#[test]
fn exact_float_conversion_and_interpolation_obey_numeric_bit_limits() {
    let fixture = strings::Fixture::new();
    let case: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-mathematics.json"
    ))
    .unwrap();
    let helpers = case["source"]
        .as_str()
        .unwrap()
        .split("def case0()")
        .next()
        .unwrap();
    for (exponent, lower, upper) in [(1023, 1023, 1024), (-1074, 1074, 1075)] {
        let source = format!(
            "{helpers}\ndef main() ret Bool =\n  let value be call Math.approximate power(base: call float(value: 2.0), exponent: call float(value: {exponent}.0))\n  return when call Math.exact number(value: value)\n    is perfect with result then\n      yield true\n    is imperfect with reason then\n      yield false\n"
        );
        for (bits, pass) in [(lower, false), (upper, true)] {
            let mut config = rava_reference::Config::default();
            config.runtime.bits = bits;
            let text = bits.to_string();
            for (engine, result) in fixture
                .both(&source, config, &[("RAVA_MAX_BITS", &text)])
                .into_iter()
                .enumerate()
            {
                if pass {
                    assert_eq!(result.unwrap(), "true\n", "engine {engine}, bits {bits}");
                } else {
                    assert!(
                        result.unwrap_err().contains("integer bit length"),
                        "engine {engine}, bits {bits}"
                    );
                }
            }
        }
    }
    let source = format!(
        "{helpers}\ndef main() ret Bool =\n  let tiny be call Math.approximate power(base: call float(value: 2.0), exponent: call float(value: -1074.0))\n  return (call exact option(value: call Stats.approximate median(in: [call float(value: 0.0), tiny]))) == (present with 0.0)\n"
    );
    for (bits, pass) in [(1075, false), (1076, true)] {
        let mut config = rava_reference::Config::default();
        config.runtime.bits = bits;
        let text = bits.to_string();
        for result in fixture.both(&source, config, &[("RAVA_MAX_BITS", &text)]) {
            if pass {
                assert_eq!(result.unwrap(), "true\n");
            } else {
                assert!(result.unwrap_err().contains("integer bit length"));
            }
        }
    }
}
