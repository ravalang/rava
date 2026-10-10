//! `Rava.String`'s number spellings on both engines (Design 72 tests 6 and
//! 11): the table of accepted and refused
//! spellings with their exact positions, renderings that parse back to their
//! values, and the budget faults before conversion.
#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use strings::*;

fn unexpected(family: &str, at: usize) -> String {
    format!(
        "imperfect with Strings.{family}.Unexpected with Strings.UnexpectedScalar {{at: {}}}",
        index(at)
    )
}
/// A Number literal for an integer spelling `value` when `operation` is
/// `parse number`.
fn result(operation: &str, value: &str) -> String {
    if operation == "parse number" && !value.contains('.') {
        format!("perfect with {value}.0")
    } else {
        format!("perfect with {value}")
    }
}
/// A String built at run time from `count` copies of `text`.
fn repeated(text: &str, count: usize) -> String {
    call(
        "repeat string",
        &[("value", &literal(text)), ("times", &count.to_string())],
    )
}
fn parse(operation: &str, text: &str, expected: String) -> (String, String) {
    (
        format!("{operation} {text:?}"),
        equal(call(operation, &[("from", &literal(text))]), expected),
    )
}

#[test]
fn spellings_are_accepted_and_refused_at_their_exact_positions_on_both_engines() {
    let mut cases = Vec::new();
    for (text, value) in [("+5", "5"), ("-0", "0"), ("1_000", "1000"), ("007", "7")] {
        for operation in ["parse integer", "parse natural", "parse number"] {
            cases.push(parse(operation, text, result(operation, value)));
        }
    }
    for (text, value) in [("0xFF", "255"), ("0xff", "255"), ("0x1_0", "16")] {
        cases.push(parse(
            "parse integer",
            text,
            format!("perfect with {value}"),
        ));
        cases.push(parse(
            "parse natural",
            text,
            format!("perfect with {value}"),
        ));
    }
    cases.push(parse("parse integer", "-0x1F", "perfect with -31".into()));
    // `1e3` and `1e+3` are accepted although the source lexer rejects them.
    for (text, value) in [
        ("1e3", "1000"),
        ("1e+3", "1000"),
        ("1E3", "1000"),
        ("1.5e3", "1500"),
        ("1.5e-2", "0.015"),
        ("1_0e5", "1000000"),
        ("2/4", "0.5"),
        ("-3/4", "-0.75"),
        ("1.0", "1"),
        ("1e0000003", "1000"),
    ] {
        cases.push(parse("parse number", text, result("parse number", value)));
    }
    for (text, at) in [
        ("", 0),
        ("1__0", 2),
        ("_1", 0),
        ("1_", 2),
        ("12_", 3),
        ("-", 1),
        (" 5", 0),
        ("5 ", 1),
        ("\u{665}", 0),
    ] {
        cases.push(parse(
            "parse integer",
            text,
            unexpected("IntegerParseIssue", at),
        ));
        cases.push(parse(
            "parse natural",
            text,
            unexpected("NaturalParseIssue", at),
        ));
        cases.push(parse(
            "parse number",
            text,
            unexpected("NumberParseIssue", at),
        ));
    }
    for (text, at) in [("0x", 2), ("0X1", 1), ("1e3", 1), ("1.5", 1), ("2/4", 1)] {
        cases.push(parse(
            "parse integer",
            text,
            unexpected("IntegerParseIssue", at),
        ));
    }
    for (text, at) in [
        (".5", 0),
        ("12.", 3),
        ("1e1_0", 3),
        ("0x", 1),
        ("0x10", 1),
        ("1e", 2),
        ("1/2e3", 3),
        ("1.5/2", 3),
    ] {
        cases.push(parse(
            "parse number",
            text,
            unexpected("NumberParseIssue", at),
        ));
    }
    cases.push(parse(
        "parse number",
        "1/0",
        "imperfect with Strings.NumberParseIssue.ZeroDenominator".into(),
    ));
    cases.push(parse(
        "parse natural",
        "-3",
        "imperfect with Strings.NaturalParseIssue.Negative".into(),
    ));
    // A 5,000-digit spelling is accepted; the source lexer stops at 4,096
    // characters.
    cases.push((
        "parse integer of 5,000 digits".into(),
        format!(
            "call digits(of: {}) == 5000",
            call("parse integer", &[("from", &repeated("9", 5_000))])
        ),
    ));
    // Each family holds only its parser's cases, so one arm is exhaustive.
    let definitions = "def digits(of parsed of Outcome of Int because Strings.IntegerParseIssue) ret Nat =
  return when parsed
    is perfect with value then
      yield call Strings.utf8 byte count(of: call Strings.render integer(value: value, base: Strings.NumberBase.Decimal))
    is imperfect with issue then
      yield call parse issue size(of: issue)
def parse issue size(of issue of Strings.IntegerParseIssue) ret Nat =
  return when issue
    is Strings.IntegerParseIssue.Unexpected with scalar then
      yield call Strings.utf8 byte count(of: \"\")
";
    checks(&Fixture::new(), definitions, &cases);
}

#[test]
fn every_rendering_parses_back_to_its_value_on_both_engines() {
    let mut cases = Vec::new();
    let bases = [
        "Strings.NumberBase.Decimal",
        "Strings.NumberBase.Hexadecimal",
    ];
    for value in [
        "0",
        "1",
        "-1",
        "255",
        "-255",
        "1000000000000000000000000000000",
        "-1180591620717411303424",
    ] {
        for base in bases {
            let rendered = call("render integer", &[("value", value), ("base", base)]);
            cases.push((
                format!("render integer {value} {base}"),
                equal(
                    call("parse integer", &[("from", &rendered)]),
                    format!("perfect with {value}"),
                ),
            ));
        }
    }
    for value in ["0", "42", "18446744073709551616"] {
        for base in bases {
            let rendered = call("render natural", &[("value", value), ("base", base)]);
            cases.push((
                format!("render natural {value} {base}"),
                equal(
                    call("parse natural", &[("from", &rendered)]),
                    format!("perfect with {value}"),
                ),
            ));
        }
    }
    for value in [
        "0.0",
        "-5.0",
        "0.75",
        "-0.375",
        "1.0e-30",
        "1234567890.0987654321",
    ] {
        let rendered = call("render fraction", &[("value", value)]);
        cases.push((
            format!("render fraction {value}"),
            equal(
                call("parse number", &[("from", &rendered)]),
                format!("perfect with {value}"),
            ),
        ));
    }
    // A fraction that is not a decimal: one third, and 22/7.
    for (value, spelling) in [("1/3", "1/3"), ("-22/7", "-22/7")] {
        cases.push((
            format!("render fraction {spelling}"),
            format!("call fraction round trip(text: {})", literal(value)),
        ));
    }
    for (value, places, spelling) in [
        ("1.5", "2", "1.50"),
        ("12.0", "2", "12.00"),
        ("12.0", "0", "12"),
        ("-0.125", "3", "-0.125"),
        ("-0.125", "5", "-0.12500"),
        ("0.001", "3", "0.001"),
        ("0.0", "2", "0.00"),
        ("-0.5", "1", "-0.5"),
    ] {
        cases.push((
            format!("render decimal {value} {places}"),
            equal(
                call("render decimal", &[("value", value), ("places", places)]),
                format!("perfect with {}", literal(spelling)),
            ),
        ));
        cases.push((
            format!("render decimal {value} {places} parses back"),
            format!("call decimal round trip(value: {value}, places: {places})"),
        ));
    }
    let more = |needed: usize| {
        format!(
            "imperfect with Strings.DecimalRenderingIssue.MorePlacesNeeded with Strings.PlacesNeeded {{needed: {needed}}}"
        )
    };
    for (value, places, expected) in [
        ("0.125", "2", more(3)),
        ("-0.5", "0", more(1)),
        ("1.0e-30", "29", more(30)),
    ] {
        cases.push((
            format!("render decimal {value} {places} needs more places"),
            equal(
                call("render decimal", &[("value", value), ("places", places)]),
                expected,
            ),
        ));
    }
    cases.push((
        "render decimal of one third does not terminate".into(),
        "call non terminating(text: \"1/3\")".into(),
    ));
    // Rounding with a mode first never leaves a value render decimal refuses.
    for mode in ["TowardZero", "Floor", "Ceiling", "NearestTiesEven"] {
        cases.push((
            format!("round number {mode} then render decimal"),
            format!("call rounds then renders(mode: RoundingMode.{mode})"),
        ));
    }
    let definitions = "def fraction round trip(text of String) ret Bool =
  return when call Strings.parse number(from: text)
    is perfect with value then
      yield (call Strings.parse number(from: call Strings.render fraction(value: value))) == (perfect with value)
    is imperfect with _ then
      yield false
def decimal round trip(value of Number, places of Nat) ret Bool =
  return when call Strings.render decimal(value: value, places: places)
    is perfect with text then
      yield (call Strings.parse number(from: text)) == (perfect with value)
    is imperfect with _ then
      yield false
def non terminating(text of String) ret Bool =
  return when call Strings.parse number(from: text)
    is perfect with value then
      yield (call Strings.render decimal(value: value, places: 100)) == (imperfect with Strings.DecimalRenderingIssue.NonTerminating)
    is imperfect with _ then
      yield false
def rounds then renders(mode of RoundingMode) ret Bool =
  return when call Strings.parse number(from: \"-22/7\")
    is perfect with value then
      yield when call Strings.render decimal(value: call round number(value: value, places: 4, mode: mode), places: 4)
        is perfect with _ then
          yield true
        is imperfect with _ then
          yield false
    is imperfect with _ then
      yield false
";
    checks(&Fixture::new(), definitions, &cases);
}

#[test]
fn spellings_beyond_the_budgets_fault_before_conversion_on_both_engines() {
    let fixture = Fixture::new();
    let program = |result: &str, expression: String| {
        format!(
            "domain App\nimport Rava.String as Strings\ndef main() ret {result} =\n  return {expression}\n"
        )
    };
    // 400,000 digits, `1e400000`, and `1e1000000` from its exponent's digit
    // count alone each fault on `integer bit length`.
    for (operation, text) in [
        ("parse integer", repeated("1", 400_000)),
        ("parse number", literal("1e400000")),
        ("parse number", literal("1e1000000")),
    ] {
        let result = if operation == "parse integer" {
            "Outcome of Int because Strings.IntegerParseIssue"
        } else {
            "Outcome of Number because Strings.NumberParseIssue"
        };
        refused(
            fixture.both(
                &program(result, call(operation, &[("from", &text)])),
                Default::default(),
                &[],
            ),
            "integer bit length",
        );
    }
    // 2^30 places cannot fit the String ceiling.
    refused(
        fixture.both(
            &program(
                "Outcome of String because Strings.DecimalRenderingIssue",
                call(
                    "render decimal",
                    &[("value", "1.5"), ("places", "1073741824")],
                ),
            ),
            Default::default(),
            &[],
        ),
        "String bytes",
    );
    // The largest decimal spelling whose estimate fits is accepted.
    let largest = program(
        "Nat",
        format!(
            "when {}\n    is perfect with value then\n      yield call Strings.utf8 byte count(of: call Strings.render integer(value: value, base: Strings.NumberBase.Hexadecimal))\n    is imperfect with _ then\n      yield 0",
            call("parse integer", &[("from", &repeated("1", 315_652))])
        ),
    );
    for result in fixture.both(&largest, Default::default(), &[]) {
        assert!(result.unwrap().trim().parse::<u64>().unwrap() > 0);
    }
}
